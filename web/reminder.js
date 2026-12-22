/* Windows 完成提醒窗：显示 Rust 推送的标题与消息，关闭按钮走 Rust 命令。 */
(function () {
  'use strict';

  const invoke =
    window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke
      ? window.__TAURI__.core.invoke
      : null;

  const card = document.getElementById('card');
  const glyph = document.getElementById('glyph');
  const title = document.getElementById('title');
  const message = document.getElementById('message');
  const dismiss = document.getElementById('dismiss');

  function show(payload) {
    if (!payload) return;
    glyph.textContent = payload.glyph || '🍅';
    title.textContent = payload.title || '完成';
    message.textContent = payload.message || '';
    card.classList.remove('is-in');
    // 强制重排，让连续完成时入场动画能重新播放。
    void card.offsetWidth;
    card.classList.add('is-in');
  }

  window.__soulReminder = { show: show };

  dismiss.addEventListener('click', function () {
    if (invoke) {
      invoke('ui_hide_reminder').catch(function () {});
    }
  });

  // 页面加载完成后主动拉一次，避免显示命令早于页面加载时内容为空。
  if (invoke) {
    invoke('ui_reminder_state')
      .then(function (payload) {
        if (payload) show(payload);
      })
      .catch(function () {});
  }
})();
