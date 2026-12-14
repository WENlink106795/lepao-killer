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
