const { test } = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
function app(invoke = async () => ({}), listen = async () => () => {}, history = { request: null, events: [] }) {
  const elements = new Map();
  function el(id) {
    if (!elements.has(id)) elements.set(id, {
      hidden: false, disabled: false, value: '', style: {}, textContent: '',
      classList: { add() {}, remove() {}, toggle() {} },
      addEventListener(type, fn) { this[type] = fn; },
      querySelector(s) { return el(id + s); },
      prepend() {}, appendChild() {}, focus() {}, scrollIntoView() {},
    });
    return elements.get(id);
  }
  const context = vm.createContext({
    window: { __TAURI__: { core: { invoke: (cmd, args) => cmd === "onshape_history" ? Promise.resolve(history) : invoke(cmd, args) }, event: { listen } }, scrollTo() {} },
    document: { addEventListener() {}, getElementById: el, querySelectorAll: () => [], createElement: () => el(Symbol()) },
    setInterval: () => 1, clearInterval, console,
  });
  vm.runInContext(fs.readFileSync(__dirname + '/app.js', 'utf8'), context);
  return { el, run: code => vm.runInContext(code, context) };
}
test('double submit starts one export', async () => {
  let starts = 0;
  const a = app(cmd => { if (cmd === 'onshape_start') { starts++; return new Promise(() => {}); } return Promise.resolve({}); });
  a.run("startOnshape({outputDir:'/exports'}); startOnshape({outputDir:'/exports'})");
  await a.run("eventsReady");
  await new Promise(setImmediate);
  assert.equal(starts, 1);
});
test('completion before start reply stays completed', async () => {
  let reply;
  const a = app(cmd => cmd === 'onshape_start' ? new Promise(r => reply = r) : Promise.resolve({}));
  const started = a.run("startOnshape({outputDir:'/exports'})");
  await a.run("eventsReady");
  await new Promise(setImmediate);
  a.run("handleEvent({type:'ended', state:'done'})");
  reply();
  await started;
  assert.equal(a.run('onshapeRunning'), false);
  assert.equal(a.el('o-stop').hidden, true);
});
test('request events display the count', () => {
  const a = app();
  a.run("handleEvent({type:'request',count:42})");
  assert.match(a.el('o-requests').textContent, /42/);
});
test('failed Fusion subscription releases busy state', async () => {
  const a = app(async () => ({}), async name => { if (name === 'fusion-progress') throw Error('Cannot listen'); return () => {}; });
  await a.el('f-install').click();
  assert.equal(a.run('fusionBusy'), false);
  assert.equal(a.el('f-install').disabled, false);
  assert.match(a.el('f-message').textContent, /Cannot listen/);
});

test('retained events restore completion and ignore live duplicates', () => {
  const a = app();
  a.run("receiveOrdered({sequence:1,output_dir:'/exports',event:{type:'step',text:'Saving'}})");
  a.run("receiveOrdered({sequence:2,event:{type:'ended',state:'canceled',message:'Stopped'}})");
  a.run("receiveOrdered({sequence:1,event:{type:'step',text:'Old'}})");
  assert.equal(a.el('o-step-text').textContent, 'Stopped');
  assert.equal(a.run('onshapeRunning'), false);
  assert.equal(a.el('o-run').hidden, false);
});
test('Stop failure restores the Stop button', async () => {
  const a = app(async cmd => { if (cmd === 'onshape_stop') throw Error('Try again'); return {}; });
  await a.el('o-stop').click();
  assert.equal(a.el('o-stop').disabled, false);
  assert.match(a.el('o-step-text').textContent, /Try again/);
});

test('snapshot restores the request once and rebuilds completed controls', async () => {
  const history = {
    request: { documents: ['document'], output_dir: '/exports', step: true },
    events: [
      { sequence: 1, output_dir: '/exports', event: { type: 'started' } },
      { sequence: 20000, event: { type: 'request', count: 19999 } },
      { sequence: 20001, event: { type: 'ended', state: 'canceled' } },
    ],
  };
  const a = app(undefined, undefined, history);
  await a.run('eventsReady');
  assert.equal(a.run('lastRequest.outputDir'), '/exports');
  assert.equal(a.el('o-resume').hidden, false);
  assert.equal(a.el('o-stop').hidden, true);
  assert.match(a.el('o-requests').textContent, /19999/);
});
test('latest terminal job snapshot rebuilds the run panel', async () => {
  const a = app(undefined, undefined, {
    request: null,
    events: [{ sequence: 50, job: 'job', output_dir: '/exports',
      event: { type: 'job_status', status: { state: 'done', saved: [] } } }],
  });
  await a.run('eventsReady');
  assert.equal(a.el('o-form').hidden, true);
  assert.equal(a.el('o-run').hidden, false);
  assert.equal(a.el('o-stop').hidden, true);
  assert.equal(a.el('o-resume').hidden, true);
  assert.equal(a.run('runFolder'), '/exports');
});
