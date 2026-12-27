import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { setImmediate } from 'node:timers/promises';
import test from 'node:test';
import { runInNewContext } from 'node:vm';

const source = readFileSync(new URL('../web/app.js', import.meta.url), 'utf8');

async function settings() {
  const config = {
    version: 1, workMinutes: 25, shortBreakMinutes: 5, longBreakMinutes: 15,
    roundsPerLongBreak: 4, notify: true, showFloat: true,
  };
  const fields = {};
  const listeners = {};
  const addEventListener = (name, fn) => { listeners[name] = fn; };
  const document = {
    getElementById(id) {
      return fields[id] ??= {
        type: ['notify', 'showFloat'].includes(id) ? 'checkbox' : 'number',
        dataset: {}, addEventListener,
      };
    },
  };
  const backend = {
    ui_platform: () => 'windows',
    ui_get_config: () => ({ ...config }),
    ui_set_config: args => ({ ...Object.assign(config, args.config) }),
  };
  const invoke = async (name, args) => backend[name](args);
  const window = { addEventListener, __TAURI__: { core: { invoke } } };
  runInNewContext(source, { window, document });
  await setImmediate();
  const submit = () => listeners.submit({ preventDefault() {} });
  return { config, fields, backend, focus: listeners.focus, submit };
}

test('重新打开设置同步托盘显隐和 CLI 改动，保留正在编辑的值', async () => {
  const { config, fields, focus, submit } = await settings();
  assert.equal(fields.showFloat.checked, true);
  config.showFloat = false;
  await focus();
  assert.equal(fields.showFloat.checked, false);
  fields.work.value = '30';
  fields.notify.checked = false;
  config.shortBreakMinutes = 8;
  await focus();
  assert.equal(fields.short.value, '8');
  assert.equal(fields.work.value, '30');
  assert.equal(fields.notify.checked, false);
  await submit();
  assert.equal(config.workMinutes, 30);
  assert.equal(config.notify, false);
  assert.equal(config.showFloat, false);
});

test('未切换焦点时提交也保留外部更新，过期的读取不能回滚保存结果', async () => {
  const { config, fields, backend, focus, submit } = await settings();
  const old = { ...config };
  const read = backend.ui_get_config;
  let finishRead;
  backend.ui_get_config = () => new Promise(resolve => { finishRead = resolve; });
  const loading = focus();
  backend.ui_get_config = read;
  config.showFloat = false;
  config.roundsPerLongBreak = 6;
  fields.work.value = '40';
  await submit();
  finishRead(old);
  await loading;
  assert.equal(config.showFloat, false);
  assert.equal(config.roundsPerLongBreak, 6);
  assert.equal(fields.work.value, '40');
  assert.equal(fields.showFloat.checked, false);
  assert.equal(fields.rounds.value, '6');
});

test('重读失败时不写旧配置，允许保留草稿重试', async () => {
  const { fields, backend, submit } = await settings();
  fields.work.value = '35';
  let writes = 0;
  backend.ui_get_config = () => { throw new Error('offline'); };
  backend.ui_set_config = () => { ++writes; };
  await submit();
  assert.equal(writes, 0);
  assert.equal(fields.form.inert, false);
  assert.equal(fields.work.value, '35');
  assert.match(fields.hint.textContent, /offline/);
});
