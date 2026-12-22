/* 设置窗只做渲染与薄调用：读写配置全部走 Rust 命令，不含业务逻辑。 */
(function () {
  'use strict';

  const invoke =
    window.__TAURI__ && window.__TAURI__.core && window.__TAURI__.core.invoke
      ? window.__TAURI__.core.invoke
      : null;

  const form = document.getElementById('form');
  const hint = document.getElementById('hint');
  const inputs = {
    work: document.getElementById('work'),
    short: document.getElementById('short'),
    long: document.getElementById('long'),
    rounds: document.getElementById('rounds'),
    notify: document.getElementById('notify'),
    showFloat: document.getElementById('showFloat'),
  };
  const floatRow = document.getElementById('floatRow');

  function say(text, tone) {
    hint.textContent = text;
    if (tone) {
      hint.dataset.tone = tone;
    } else {
      delete hint.dataset.tone;
    }
  }

  function fill(config) {
    inputs.work.value = String(config.workMinutes);
    inputs.short.value = String(config.shortBreakMinutes);
    inputs.long.value = String(config.longBreakMinutes);
    inputs.rounds.value = String(config.roundsPerLongBreak);
    inputs.notify.checked = Boolean(config.notify);
    inputs.showFloat.checked = config.showFloat !== false;
  }

  function readInt(field, min, max) {
    const value = Number(field.value);
    if (!Number.isInteger(value) || value < min || value > max) {
      return null;
    }
    return value;
  }

  async function load() {
    if (!invoke) {
      say('无法连到应用后端，请从菜单栏 / 托盘重新打开设置。', 'bad');
      return;
    }
    try {
      fill(await invoke('ui_get_config'));
      await detectPlatform();
      say(' ');
    } catch (error) {
      say('读取配置失败：' + String(error), 'bad');
    }
  }

  async function detectPlatform() {
    if (!invoke) {
      floatRow.hidden = true;
      return;
    }
    try {
      const platform = await invoke('ui_platform');
      // macOS 没有小浮窗，保留原有设置窗内容不变。
      floatRow.hidden = platform !== 'windows';
    } catch (_) {
      floatRow.hidden = true;
    }
  }

  form.addEventListener('submit', async (event) => {
    event.preventDefault();
    if (!invoke) {
      say('无法连到应用后端，请从菜单栏 / 托盘重新打开设置。', 'bad');
      return;
    }
    const work = readInt(inputs.work, 1, 180);
    const short = readInt(inputs.short, 1, 180);
    const long = readInt(inputs.long, 1, 180);
    const rounds = readInt(inputs.rounds, 1, 12);
    if (work === null) return say('专注时长需要 1–180 的整数分钟。', 'bad');
    if (short === null) return say('短休时长需要 1–180 的整数分钟。', 'bad');
    if (long === null) return say('长休时长需要 1–180 的整数分钟。', 'bad');
    if (rounds === null) return say('轮数需要 1–12 的整数。', 'bad');

    try {
      const saved = await invoke('ui_set_config', {
        config: {
          version: 1,
          workMinutes: work,
          shortBreakMinutes: short,
          longBreakMinutes: long,
          roundsPerLongBreak: rounds,
          notify: inputs.notify.checked,
          showFloat: inputs.showFloat.checked,
        },
      });
      fill(saved);
      say('已保存，下一段生效。', 'ok');
    } catch (error) {
      say('保存失败：' + String(error), 'bad');
    }
  });

  document.getElementById('close').addEventListener('click', async () => {
    if (invoke) {
      try {
        await invoke('ui_hide');
      } catch (_) {
        window.close();
      }
    } else {
      window.close();
    }
  });

  load();
})();
