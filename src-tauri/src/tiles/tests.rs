//! Unit tests for Fluent Dark tile filtering, memory LRU, and disk cache.

use super::*;
use image::{Rgba, RgbaImage};

fn temp_cache_dir(tag: &str) -> PathBuf {
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "budao_rs_tiles_{tag}_{}_{}",
        std::process::id(),
        seq
    ));
    let _ignored = fs::create_dir_all(&dir);
    dir
}

#[test]
fn test_fluent_dark_filter_tints_white_to_dark_slate_and_preserves_cool_water() {
    let mut img = RgbaImage::new(2, 1);
    img.put_pixel(0, 0, Rgba([255, 255, 255, 255]));
    img.put_pixel(1, 0, Rgba([170, 210, 255, 255]));

    let dark = apply_dark_map_filter(&img);
    let bg = dark.get_pixel(0, 0).0;
    assert_eq!(bg, [13, 17, 26, 255]);

    let water = dark.get_pixel(1, 0).0;
    assert!(water[2] > water[0], "expected cool blue water, got {:?}", water);
    assert!(water[2] <= 232 && water[0] >= 13);
}

#[test]
fn test_tile_cache_disk_lru_data_url_and_clear() {
    let dir = temp_cache_dir("lru");
    let cache = TileCache::new(Some(dir.clone())).with_max_entries(2);

    let mut img = RgbaImage::new(4, 4);
    for p in img.pixels_mut() {
        *p = Rgba([240, 240, 240, 255]);
    }
    let dark_png = encode_rgba_png(&apply_dark_map_filter(&img)).unwrap();

    cache.put_tile_png("dark", 17, 100, 200, &dark_png).unwrap();
    assert!(cache.tile_path("amap_dark", 17, 100, 200).is_file());

    let url = cache.fetch_tile_data_url("amap_dark", 17, 100, 200).unwrap();
    assert!(url.starts_with("data:image/png;base64,"));
    let stats1 = cache.get_stats();
    assert_eq!(stats1.mem_hits, 1);

    cache.put_tile_png("amap_dark", 17, 101, 200, &dark_png).unwrap();
    cache.put_tile_png("amap_dark", 17, 102, 200, &dark_png).unwrap();
    assert_eq!(cache.mem_len(), 2);

    let disk_hit_url = cache.fetch_tile_data_url("amap_dark", 17, 100, 200).unwrap();
    assert_eq!(disk_hit_url, url);
    let stats2 = cache.get_stats();
    assert_eq!(stats2.disk_hits, 1);

    assert!(cache.fetch_tile_data_url("offline", 17, 1, 1).is_none());
    assert_eq!(cache.get_stats().failed, 0);

    let removed = cache.clear_disk_cache();
    assert_eq!(removed, 3);
    assert_eq!(cache.mem_len(), 0);
    assert!(cache.get_cached_png("amap_dark", 17, 100, 200).is_none());

    let _ignored = fs::remove_dir_all(&dir);
}

#[test]
fn test_negative_cooldown_and_retry_failed() {
    let dir = temp_cache_dir("cooldown");
    let cache = TileCache::new(Some(dir.clone()));

    {
        let mut guard = cache.mem.lock().unwrap();
        let until = Instant::now() + Duration::from_secs(30);
        let key = TileKey {
            layer: "osm".to_string(),
            z: 17,
            x: 1,
            y: 2,
        };
        let _prev = guard.failed_until.insert(key, until);
    }
    assert!(cache.fetch_tile_png("osm", 17, 1, 2).is_none());
    assert_eq!(cache.retry_failed(), 1);
    assert_eq!(cache.retry_failed(), 0);

    let _ignored = fs::remove_dir_all(&dir);
}

#[test]
fn fetch_outcome_reports_cooldown_after_failure() {
    let dir = temp_cache_dir("outcome_cooldown");
    let cache = TileCache::new(Some(dir.clone()));
    cache.insert_failed_until_for_test("osm", 17, 10, 20, Duration::from_secs(10));

    match cache.fetch_tile_outcome("osm", 17, 10, 20) {
        TileFetchOutcome::Cooldown { retry_after_ms } => {
            assert!(
                retry_after_ms > 0 && retry_after_ms <= 10_000,
                "expected 0 < retry_after_ms <= 10000, got {retry_after_ms}"
            );
        }
        other => panic!("expected Cooldown, got {other:?}"),
    }

    let _ignored = fs::remove_dir_all(&dir);
}

#[test]
fn fetch_outcome_reports_pending_when_inflight() {
    let dir = temp_cache_dir("outcome_pending");
    let cache = TileCache::new(Some(dir.clone()));
    cache.insert_inflight_for_test("osm", 17, 11, 22);

    assert_eq!(
        cache.fetch_tile_outcome("osm", 17, 11, 22),
        TileFetchOutcome::Pending
    );

    let _ignored = fs::remove_dir_all(&dir);
}

#[test]
fn fetch_outcome_ready_from_disk_cache() {
    let dir = temp_cache_dir("outcome_disk");
    let writer = TileCache::new(Some(dir.clone()));
    let img = RgbaImage::from_pixel(4, 4, Rgba([20, 30, 40, 255]));
    let png = encode_rgba_png(&img).unwrap();
    writer.put_tile_png("amap_vec", 16, 123, 456, &png).unwrap();

    // Use a fresh TileCache instance with empty memory LRU to ensure disk cache hit.
    let reader = TileCache::new(Some(dir.clone()));
    match reader.fetch_tile_outcome("amap_vec", 16, 123, 456) {
        TileFetchOutcome::Ready {
            png: loaded,
            from_cache,
        } => {
            assert!(from_cache);
            assert_eq!(loaded, png);
        }
        other => panic!("expected Ready from disk cache, got {other:?}"),
    }

    let _ignored = fs::remove_dir_all(&dir);
}

#[test]
fn offline_layer_is_unsupported() {
    let dir = temp_cache_dir("outcome_offline");
    let cache = TileCache::new(Some(dir.clone()));

    assert_eq!(
        cache.fetch_tile_outcome("offline", 17, 1, 1),
        TileFetchOutcome::Unsupported
    );

    let _ignored = fs::remove_dir_all(&dir);
}

struct FakeOfflineSource {
    cached: std::collections::HashSet<(String, u32, u32, u32)>,
    pending_tile: Option<(String, u32, u32, u32)>,
    delay_ms: u64,
    fetch_calls: std::sync::Mutex<std::collections::HashMap<(String, u32, u32, u32), usize>>,
}

impl FakeOfflineSource {
    fn new() -> Self {
        Self {
            cached: std::collections::HashSet::new(),
            pending_tile: None,
            delay_ms: 0,
            fetch_calls: std::sync::Mutex::new(std::collections::HashMap::new()),
        }
    }

    fn calls_for(&self, layer: &str, z: u32, x: u32, y: u32) -> usize {
        self.fetch_calls
            .lock()
            .unwrap()
            .get(&(layer.to_string(), z, x, y))
            .copied()
            .unwrap_or(0)
    }
}

impl TileSource for FakeOfflineSource {
    fn has_cached_on_disk(&self, layer: &str, z: u32, x: u32, y: u32) -> bool {
        self.cached.contains(&(layer.to_string(), z, x, y))
    }

    fn fetch(&self, layer: &str, z: u32, x: u32, y: u32) -> TileFetchOutcome {
        if self.delay_ms > 0 {
            std::thread::sleep(Duration::from_millis(self.delay_ms));
        }
        {
            let mut map = self.fetch_calls.lock().unwrap();
            *map.entry((layer.to_string(), z, x, y)).or_insert(0) += 1;
        }
        if self
            .pending_tile
            .as_ref()
            .is_some_and(|t| t.0 == layer && t.1 == z && t.2 == x && t.3 == y)
        {
            return TileFetchOutcome::Pending;
        }
        TileFetchOutcome::Ready {
            png: vec![0x89, b'P', b'N', b'G', 0, 1, 2, 3],
            from_cache: false,
        }
    }
}

fn wait_job_finished(timeout: Duration) -> OfflineJobStatus {
    let deadline = Instant::now() + timeout;
    loop {
        let st = job_status();
        if st.state != JobState::Running {
            return st;
        }
        assert!(Instant::now() < deadline, "timed out waiting for job: {st:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn tile_x_y_known_values() {
    use super::offline_job::{lat_to_tile_y, lon_to_tile_x};

    assert_eq!(lon_to_tile_x(-180.0, 1), 0);
    assert_eq!(lon_to_tile_x(0.0, 1), 1);
    assert_eq!(lat_to_tile_y(0.0, 1), 1);

    assert_eq!(lon_to_tile_x(-180.0, 0), 0);
    assert_eq!(lon_to_tile_x(120.0, 0), 0);
    assert_eq!(lat_to_tile_y(39.9, 0), 0);
    assert_eq!(
        tile_xy_range(
            "osm",
            WgsBbox {
                lat_min: -10.0,
                lon_min: -10.0,
                lat_max: 10.0,
                lon_max: 10.0,
            },
            0
        ),
        (0, 0, 0, 0)
    );
}

#[test]
fn tile_range_orders_lat_to_y_correctly() {
    use super::offline_job::lat_to_tile_y;

    let bbox = WgsBbox {
        lat_min: 39.9037,
        lon_min: 116.3925,
        lat_max: 39.9137,
        lon_max: 116.4025,
    };
    let (x0, x1, y0, y1) = tile_xy_range("osm", bbox, 16);
    assert!(x0 <= x1);
    assert!(y0 <= y1);
    assert_eq!(y0, lat_to_tile_y(bbox.lat_max, 16));
    assert_eq!(y1, lat_to_tile_y(bbox.lat_min, 16));
}

#[test]
fn count_matches_enumerate() {
    let req = OfflineRequest {
        layers: vec!["amap_vec".to_string(), "osm".to_string()],
        bbox: WgsBbox {
            lat_min: 39.900,
            lon_min: 116.390,
            lat_max: 39.915,
            lon_max: 116.410,
        },
        z_min: 14,
        z_max: 16,
        include_roads: false,
    };
    let enumerated = enumerate_tiles(&req);
    let counted = count_tiles(&req);
    assert_eq!(counted, enumerated.len());

    let mut manual = 0usize;
    for layer in &req.layers {
        for z in req.z_min..=req.z_max {
            let (x0, x1, y0, y1) = tile_xy_range(layer, req.bbox, z);
            manual += (x1 - x0 + 1) as usize * (y1 - y0 + 1) as usize;
        }
    }
    assert_eq!(counted, manual);
}

#[test]
fn gcj_layer_shifts_tile_range_at_z18() {
    // 天安门附近小范围，Z18 单张瓦片约 150m，GCJ-02 偏移数百米必然跨格
    let bbox = WgsBbox {
        lat_min: 39.9082,
        lon_min: 116.3970,
        lat_max: 39.9092,
        lon_max: 116.3980,
    };
    let amap = tile_xy_range("amap_vec", bbox, 18);
    let osm = tile_xy_range("osm", bbox, 18);
    assert_ne!(amap, osm);
}

#[test]
fn estimate_flags_over_limit() {
    let _guard = super::offline_job::lock_job_for_test();
    let req = OfflineRequest {
        layers: vec!["osm".to_string()],
        bbox: WgsBbox {
            lat_min: 39.80,
            lon_min: 116.25,
            lat_max: 40.05,
            lon_max: 116.55,
        },
        z_min: 14,
        z_max: 18,
        include_roads: false,
    };
    let src = std::sync::Arc::new(FakeOfflineSource::new());
    let est = estimate(&req, src.as_ref());
    assert!(est.total > OFFLINE_MAX_TILES);
    assert!(est.over_limit);
    assert_eq!(est.limit, OFFLINE_MAX_TILES);

    let err = start_job(req, src, 1000).unwrap_err();
    assert!(err.contains("5000"), "unexpected error: {err}");
}

#[test]
fn estimate_counts_cached_tiles() {
    let req = OfflineRequest {
        layers: vec!["amap_vec".to_string()],
        bbox: WgsBbox {
            lat_min: 39.900,
            lon_min: 116.390,
            lat_max: 39.920,
            lon_max: 116.410,
        },
        z_min: 15,
        z_max: 16,
        include_roads: false,
    };
    let tiles = enumerate_tiles(&req);
    assert!(tiles.len() >= 4);

    let mut src = FakeOfflineSource::new();
    let half = tiles.len() / 2;
    for t in tiles.iter().take(half) {
        let _ = src.cached.insert(t.clone());
    }

    let est = estimate(&req, &src);
    assert_eq!(est.total, tiles.len());
    assert_eq!(est.cached, half);
    assert_eq!(est.to_download, tiles.len() - half);
    assert!(!est.over_limit);
    assert_eq!(est.est_bytes, (tiles.len() - half) as u64 * 20 * 1024);
}

#[test]
fn job_can_be_cancelled() {
    let _guard = super::offline_job::lock_job_for_test();
    let req = OfflineRequest {
        layers: vec!["osm".to_string()],
        bbox: WgsBbox {
            lat_min: 39.895,
            lon_min: 116.385,
            lat_max: 39.925,
            lon_max: 116.425,
        },
        z_min: 16,
        z_max: 16,
        include_roads: false,
    };
    let total = count_tiles(&req);
    assert!(total >= 20, "expected >= 20 tiles for cancel test, got {total}");

    let mut src = FakeOfflineSource::new();
    src.delay_ms = 20;
    let src = std::sync::Arc::new(src);

    let started = start_job(req, src, 1000).unwrap();
    assert_eq!(started.state, JobState::Running);

    std::thread::sleep(Duration::from_millis(60));
    let _ = cancel_job();
    let final_st = wait_job_finished(Duration::from_secs(5));

    assert_eq!(final_st.state, JobState::Cancelled);
    assert!(final_st.done < final_st.total);
}

#[test]
fn job_rejects_second_concurrent_start() {
    let _guard = super::offline_job::lock_job_for_test();
    let req = OfflineRequest {
        layers: vec!["osm".to_string()],
        bbox: WgsBbox {
            lat_min: 39.900,
            lon_min: 116.390,
            lat_max: 39.920,
            lon_max: 116.410,
        },
        z_min: 16,
        z_max: 16,
        include_roads: false,
    };
    let mut src = FakeOfflineSource::new();
    src.delay_ms = 25;
    let src = std::sync::Arc::new(src);

    let first = start_job(req.clone(), std::sync::Arc::clone(&src) as _, 1000).unwrap();
    assert_eq!(first.state, JobState::Running);

    let second = start_job(req, src, 1000);
    assert!(second.is_err());

    let _ = cancel_job();
    let _ = wait_job_finished(Duration::from_secs(5));
}

#[test]
fn pending_is_requeued_then_counted_failed() {
    let _guard = super::offline_job::lock_job_for_test();
    let req = OfflineRequest {
        layers: vec!["osm".to_string()],
        bbox: WgsBbox {
            lat_min: 39.905,
            lon_min: 116.395,
            lat_max: 39.912,
            lon_max: 116.405,
        },
        z_min: 15,
        z_max: 15,
        include_roads: false,
    };
    let tiles = enumerate_tiles(&req);
    assert!(tiles.len() >= 2, "expected at least 2 tiles, got {}", tiles.len());
    let target = tiles[0].clone();

    let mut src = FakeOfflineSource::new();
    src.pending_tile = Some(target.clone());
    let src = std::sync::Arc::new(src);

    let _ = start_job(req, std::sync::Arc::clone(&src) as _, 1000).unwrap();
    let final_st = wait_job_finished(Duration::from_secs(5));

    assert_eq!(final_st.state, JobState::Done);
    assert_eq!(final_st.failed, 1);
    assert_eq!(final_st.done, tiles.len() - 1);
    assert_eq!(src.calls_for(&target.0, target.1, target.2, target.3), 4);
}
