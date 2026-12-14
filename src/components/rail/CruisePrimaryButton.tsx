import { Pause, Play } from 'lucide-react';
import { cruiseButtonState } from '../../runState';
import type { TickState } from '../../types';

/** 三态巡航主按钮：开始沿路巡航 -> 暂停 (Space) -> 继续沿路巡航。 */
export function CruisePrimaryButton({
  tick,
  size = 'lg',
  onStart,
  onPause,
}: {
  tick: TickState;
  size?: 'lg' | 'sm';
  onStart: () => void;
  onPause: () => void;
}) {
  const state = cruiseButtonState(tick);
  const sizeClass = size === 'sm' ? 'btn-sm' : 'btn-lg btn-block';
  const iconSize = size === 'sm' ? 12 : 14;

  if (state === 'pause') {
    return (
      <button
        type="button"
        className={`btn btn-secondary ${sizeClass}`}
        onClick={onPause}
        data-tip-title="暂停沿路巡航"
        data-tip="立即停表并保存断点，之后可改线再继续"
        data-tip-kbd="Space"
      >
        <Pause size={iconSize} />
        暂停 (Space)
      </button>
    );
  }

  const isResume = state === 'resume';
  return (
    <button
      type="button"
      className={`btn btn-primary ${sizeClass}`}
      onClick={onStart}
      data-tip-title={isResume ? '零瞬移断点续跑' : '开始沿规划路线自动巡航'}
      data-tip={
        isResume
          ? '从当前实时停留坐标平滑步行/跑步接入最新轨迹，保留全部已跑里程与打卡记录，绝不瞬移回起点！'
          : '按设定的拟人随机配速与耦合步频开始沿路线自动巡航（起跑前请确认已在模拟器 App 内点击开始跑步）。'
      }
    >
      <Play size={iconSize} />
      {isResume ? '继续沿路巡航' : '开始沿路巡航'}
    </button>
  );
}
