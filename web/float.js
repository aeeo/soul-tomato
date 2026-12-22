/* Windows 小浮窗：只做渲染与薄调用；状态读写全部经 Rust 命令，不含业务逻辑。 */
(function () {
  'use strict';

  const invoke =
    window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke
      ? window.__TAURI__.core.invoke
      : null;

  const card = document.getElementById('card');
  const drag = document.getElementById('drag');
  const close = document.getElementById('close');
  const glyph = document.getElementById('glyph');
  const time = document.getElementById('time');
  const phase = document.getElementById('phase');
  const state = document.getElementById('state');

  let pulseTimer = null;

  function apply(payload) {
    if (!payload) return;
    card.dataset.status = payload.status || 'idle';
    glyph.textContent = payload.phaseGlyph || '';
    time.textContent = payload.remainingText || '--:--';
    phase.textContent = payload.phaseLabel || '';
    state.textContent = payload.statusLabel || '';
  }

  async function refresh() {
    if (!invoke) return;
    try {
      apply(await invoke('ui_float_state'));
    } catch (error) {
      // 页面加载早于后端可用时不报错，下一次刷新会补上。
      console.warn('读取小浮窗状态失败：' + String(error));
    }
  }

  window.__soulFloat = {
    update: function (payload) {
      apply(payload);
    },
    pulse: function (title) {
      card.classList.remove('is-done');
      // 强制重排，让连续完成时动画能重新播放。
      void card.offsetWidth;
      card.classList.add('is-done');
      if (title) state.textContent = title;
      if (pulseTimer) clearTimeout(pulseTimer);
      pulseTimer = setTimeout(function () {
        card.classList.remove('is-done');
        refresh();
      }, 1900);
    },
  };

  // 拖动：Rust 端调用 WebviewWindow::start_dragging（窗口为 WS_EX_NOACTIVATE，不会抢焦点）。
  drag.addEventListener('pointerdown', function (event) {
    if (event.button !== 0 || !invoke) return;
    event.preventDefault();
    invoke('ui_float_drag').catch(function () {});
  });

  close.addEventListener('pointerdown', function (event) {
    event.stopPropagation();
  });

  close.addEventListener('click', function (event) {
    event.stopPropagation();
    if (invoke) {
      invoke('ui_set_show_float', { visible: false }).catch(function () {});
    }
  });

  refresh();
})();
