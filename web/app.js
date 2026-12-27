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
    workMinutes: document.getElementById('work'),
    shortBreakMinutes: document.getElementById('short'),
    longBreakMinutes: document.getElementById('long'),
    roundsPerLongBreak: document.getElementById('rounds'),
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

  // 设置窗隐藏后会复用。以最近一次读取的值区分本地草稿和未修改的字段。
  let baseline = null;
  let revision = 0;
  let saving = false;

  function fill(config, preserveDraft = false) {
    for (const [key, field] of Object.entries(inputs)) {
      const checkbox = field.type === 'checkbox';
      const prop = checkbox ? 'checked' : 'value';
      if (preserveDraft && baseline) {
        const previous = checkbox ? baseline[key] : String(baseline[key]);
        if (field[prop] !== previous) continue;
      }
      field[prop] = checkbox ? config[key] : String(config[key]);
      field.disabled = false;
    }
    baseline = config;
  }

  function readInt(field, min, max) {
    const value = Number(field.value);
    if (!Number.isInteger(value) || value < min || value > max) {
      return null;
    }
    return value;
  }

  async function load() {
    if (saving) return;
    const current = ++revision;
    if (!invoke) {
      say('无法连到应用后端，请从菜单栏 / 托盘重新打开设置。', 'bad');
      return;
    }
    try {
      const config = await invoke('ui_get_config');
      if (current !== revision) return;
      fill(config, true);
      say(' ');
    } catch (error) {
      if (current !== revision) return;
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
    if (!baseline || saving) return;
    const work = readInt(inputs.workMinutes, 1, 180);
    const short = readInt(inputs.shortBreakMinutes, 1, 180);
    const long = readInt(inputs.longBreakMinutes, 1, 180);
    const rounds = readInt(inputs.roundsPerLongBreak, 1, 12);
    if (work === null) return say('专注时长需要 1–180 的整数分钟。', 'bad');
    if (short === null) return say('短休时长需要 1–180 的整数分钟。', 'bad');
    if (long === null) return say('长休时长需要 1–180 的整数分钟。', 'bad');
    if (rounds === null) return say('轮数需要 1–12 的整数。', 'bad');

    const draft = {
      workMinutes: work,
      shortBreakMinutes: short,
      longBreakMinutes: long,
      roundsPerLongBreak: rounds,
      notify: inputs.notify.checked,
      showFloat: inputs.showFloat.checked,
    };
    saving = true;
    form.inert = true;
    ++revision;
    try {
      // 托盘、浮窗和 CLI 也能改配置。提交前重读，只应用用户编辑过的字段。
      const config = await invoke('ui_get_config');
      for (const [key, value] of Object.entries(draft)) {
        if (value !== baseline[key]) config[key] = value;
      }
      const saved = await invoke('ui_set_config', { config });
      fill(saved);
      say('已保存，下一段生效。', 'ok');
    } catch (error) {
      say('保存失败：' + String(error), 'bad');
    } finally {
      saving = false;
      form.inert = false;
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

  for (const field of Object.values(inputs)) field.disabled = true;
  window.addEventListener('focus', load);
  detectPlatform();
  load();
})();
