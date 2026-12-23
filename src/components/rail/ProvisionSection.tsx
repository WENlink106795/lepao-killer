/**
 * System tab inspector cards: campus `.campus.json` sideloading, MuMu12 & Lepao 4.3.1
 * provisioning, 7-item preflight checklist, and UI/cache preferences.
 */

import { useEffect, useState } from 'react';
import { AlertTriangle, CheckCircle2, Download, Upload, Wrench, XCircle } from 'lucide-react';
import type { CampusProfile, LatLon, PreflightReport } from '../../types';
import { UpdateSection } from './UpdateSection';

interface ProvisionSectionProps {
  campus: CampusProfile;
  startPos: LatLon;
  amapKey: string;
  runTargetMode: 'lepao_app' | 'wechat_miniapp';
  hideCursorOnTip: boolean;
  preflight: PreflightReport | null;
  busyAction: string | null;
  onImportCampus: () => void;
  onExportCampus: () => void;
  onRunPreflight: () => void;
  onProvisionMumu12: () => void;
  onProvisionLepao431: () => void;
  onProvisionWechat: () => void;
  onProvisionQq: () => void;
  onApplyAntiUpdate: () => void;
  onSaveRunTargetMode: (mode: 'lepao_app' | 'wechat_miniapp') => void;
  onOpenGuide: () => void;
  onToggleHideCursorOnTip: (next: boolean) => void;
  onSaveAmapKey: (key: string) => void;
  onReadMumuGps: () => void;
  onClearTileCache: () => void;
}

export function ProvisionSection(props: ProvisionSectionProps) {
  const { campus, preflight, busyAction } = props;
  const [amapKeyDraft, setAmapKeyDraft] = useState(props.amapKey);

  useEffect(() => {
    setAmapKeyDraft(props.amapKey);
  }, [props.amapKey]);

  return (
    <>
      <section className="rail-card">
        <div className="rail-card-head">
          <span className="rail-card-title">校区侧载 (CAMPUS · Android 12)</span>
          <span className="status-pill is-success" style={{ height: 19, fontSize: '0.61rem' }}>
            {campus.campusId}
          </span>
        </div>
        <div style={{ fontSize: '0.73rem', fontWeight: 600 }}>{campus.campusName}</div>
        <div style={{ fontSize: '0.67rem', color: 'var(--text-tertiary)' }}>{campus.address}</div>
        <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 6, marginTop: 2 }}>
          <button type="button" className="btn btn-secondary btn-sm" onClick={props.onImportCampus} data-tip-title="导入自定义校区档案 (.campus.json)" data-tip="载入学校专属配置文件（含默认起点、6点操场锚点、常用地标与离线路网）。">
            <Upload size={12} />
            导入 .campus.json
          </button>
          <button type="button" className="btn btn-secondary btn-sm" onClick={props.onExportCampus} data-tip-title="导出当前校区配置" data-tip="把当前校区配置导出为标准 .campus.json 备份或分享。">
            <Download size={12} />
            导出校区文件
          </button>
        </div>
      </section>

      <section className="rail-card">
        <div className="rail-card-head">
          <span className="rail-card-title">
            <Wrench size={13} />
            MuMu12 & 运行目标部署
          </span>
        </div>

        <div
          style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 5, marginBottom: 4 }}
          data-tip-title="选择校园跑载体形态"
          data-tip="普通高校选「独立版 4.3.1」；若本校步道乐跑为校方定制版且只能通过微信小程序打开，请切到「校方微信小程序」，环境自检与 OCR 守卫会自动适配。"
        >
          <button
            type="button"
            className={`btn btn-xs ${props.runTargetMode === 'lepao_app' ? 'btn-primary' : 'btn-secondary'}`}
            onClick={() => props.onSaveRunTargetMode('lepao_app')}
          >
            乐跑 4.3.1 独立版
          </button>
          <button
            type="button"
            className={`btn btn-xs ${props.runTargetMode === 'wechat_miniapp' ? 'btn-primary' : 'btn-secondary'}`}
            onClick={() => props.onSaveRunTargetMode('wechat_miniapp')}
          >
            校方微信小程序
          </button>
        </div>

        {props.runTargetMode === 'wechat_miniapp' && (
          <div
            style={{
              fontSize: '0.66rem',
              lineHeight: 1.45,
              padding: '6px 8px',
              marginBottom: 4,
              borderRadius: 'var(--radius-sm)',
              border: '1px solid rgba(245, 158, 11, 0.35)',
              background: 'rgba(245, 158, 11, 0.08)',
              color: 'var(--text-secondary)',
            }}
          >
            <b>校方定制微信小程序模式</b>：GPS 与 33Hz 步频由系统层直接注入，对小程序原生生效；环境体检自动改为核验微信宿主，OCR 仅保留居中人脸/安全验证守卫防止误停。
            <div style={{ color: 'var(--warning)', marginTop: 2 }}>
              ⚠️ 微信对模拟器风控极严：请先用「一键配 MuMu12」切至 DirectX 模式，登录前关代理且勿提前传送定位，慎用主力微信大号。
            </div>
          </div>
        )}

        <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 6 }}>
          <button type="button" className="btn btn-primary btn-sm" disabled={busyAction !== null} onClick={props.onRunPreflight} data-tip-title="MuMu12 环境 7 项安全体检" data-tip="一键核查 Android 12 版本、1080×1920 竖屏比例、乐跑 4.3.1 版本号、非 Root 状态、Mock Location 隐身与传感器状态。">
            环境7项自检
          </button>
          <button type="button" className="btn btn-secondary btn-sm" disabled={busyAction !== null} onClick={props.onProvisionMumu12} data-tip-title="下载最新版官方 MuMu & 配置 Android 12 (DirectX)" data-tip="若电脑未装模拟器，自动从网易官网拉取最新版 MuMu 官方安装引导器并申请 Windows UAC 管理员权限安装；随后自动配置 Android 12、DirectX 渲染模式（兼容微信）、关闭 ROOT 与 1080×1920 竖屏。">
            {busyAction === 'mumu12' ? '下载部署中…' : '一键配 MuMu12'}
          </button>
          <button type="button" className="btn btn-soft btn-sm" disabled={busyAction !== null} onClick={props.onProvisionLepao431} data-tip-title="一键联网下载并安装步道乐跑 v4.3.1" data-tip="自动从国内直连高速镜像 / 系统代理下载官方 v4.3.1 (versionCode 231) 稳定版，强制校验 SHA-256 防篡改，自动降级/装入模拟器并锁定防更新（避免新版 4.3.3+ 闪退）。">
            {busyAction === 'lepao' ? '下载安装中…' : '下载装乐跑 4.3.1'}
          </button>
          <button type="button" className="btn btn-secondary btn-sm" disabled={busyAction !== null} onClick={props.onApplyAntiUpdate} data-tip-title="锁定应用防自动更新策略" data-tip="通过 ADB 禁用客户端自升级安装权限 (REQUEST_INSTALL_PACKAGES=deny) 与模拟器商店自动更新，防止被静默升级到高风控版本。">
            {busyAction === 'anti' ? '正在锁定…' : '锁定防更新'}
          </button>
          <button type="button" className="btn btn-secondary btn-sm" disabled={busyAction !== null} onClick={props.onProvisionWechat} data-tip-title="从微信官网一键下载并安装最新版 64 位微信（注意风控）" data-tip="⚠️ 微信对模拟器风控极严，若账号已绑 QQ 建议优先用 QQ 授权登录。确需微信授权时点击此处从 weixin.qq.com 获取最新版 64 位 APK（请配合 DirectX 模式，授权后立刻退出微信）。">
            {busyAction === 'wechat' ? '装微信中…' : '装最新版微信 (64位)'}
          </button>
          <button type="button" className="btn btn-secondary btn-sm" disabled={busyAction !== null} onClick={props.onProvisionQq} data-tip-title="从 QQ 官网一键下载并安装最新版 64 位 QQ" data-tip="自动访问 QQ 官网 (im.qq.com) 解析最新 64 位 (arm64) Android APK 直链并校验下载，通过 ADB 自动安装到当前 MuMu 模拟器。">
            {busyAction === 'qq' ? '装 QQ 中…' : '装最新版 QQ (64位)'}
          </button>
        </div>

        {preflight && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 4, marginTop: 4 }}>
            {preflight.items.map((item) => (
              <div key={item.id} className="list-row" style={{ alignItems: 'flex-start' }}>
                {item.status === 'pass' ? (
                  <CheckCircle2 size={13} style={{ color: 'var(--success)', flexShrink: 0, marginTop: 2 }} />
                ) : item.status === 'warn' ? (
                  <AlertTriangle size={13} style={{ color: 'var(--warning)', flexShrink: 0, marginTop: 2 }} />
                ) : (
                  <XCircle size={13} style={{ color: 'var(--danger)', flexShrink: 0, marginTop: 2 }} />
                )}
                <div style={{ minWidth: 0 }}>
                  <div style={{ fontSize: '0.71rem', fontWeight: 600 }}>{item.label}</div>
                  <div style={{ fontSize: '0.64rem', color: 'var(--text-tertiary)' }}>{item.detail}</div>
                </div>
              </div>
            ))}
          </div>
        )}
      </section>

      <section className="rail-card">
        <div className="rail-card-head">
          <span className="rail-card-title">偏好与缓存</span>
          <button type="button" className="btn btn-ghost btn-xs" onClick={props.onOpenGuide} data-tip-title="打开完整图文操作提示弹窗" data-tip="查看新手四步指南、画布鼠标手势与常见问题解答。" data-tip-kbd="F1">
            操作指南
          </button>
        </div>

        <div className="toggle-row" data-tip-title="悬浮注释浮现时隐藏指针" data-tip="开启后，当鼠标停留在按钮上浮现操作注释卡片时，会自动隐藏鼠标箭头避免遮挡提示文字；轻轻移动鼠标即刻恢复。">
          <div>
            <div className="toggle-label">悬浮注释时隐藏指针</div>
            <div className="toggle-desc">防鼠标遮挡提示文字，微移即恢复</div>
          </div>
          <button type="button" role="switch" className="switch" aria-checked={props.hideCursorOnTip} onClick={() => props.onToggleHideCursorOnTip(!props.hideCursorOnTip)} />
        </div>

        <div>
          <div style={{ fontSize: '0.66rem', color: 'var(--text-tertiary)', marginBottom: 4 }}>
            高德 Web Key (可选 · 存本地 console_ui.json)
          </div>
          <div style={{ display: 'flex', gap: 5 }}>
            <input
              type="password"
              className="input mono"
              value={amapKeyDraft}
              placeholder="留空则使用本地参考地标搜索"
              onChange={(e) => setAmapKeyDraft(e.target.value)}
            />
            <button type="button" className="btn btn-secondary btn-xs" onClick={() => props.onSaveAmapKey(amapKeyDraft.trim())}>
              保存
            </button>
          </div>
        </div>
        <div className="mono tabular-nums" style={{ fontSize: '0.67rem', color: 'var(--text-secondary)' }}>
          起跑坐标：{props.startPos.lat.toFixed(6)}, {props.startPos.lon.toFixed(6)}
        </div>
        <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', gap: 6 }}>
          <button type="button" className="btn btn-secondary btn-xs" onClick={props.onReadMumuGps}>读取 MuMu GPS</button>
          <button type="button" className="btn btn-secondary btn-xs" onClick={props.onClearTileCache}>清空瓦片缓存</button>
        </div>
      </section>

      <UpdateSection />
    </>
  );
}
