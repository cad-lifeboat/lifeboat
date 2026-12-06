'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const html = fs.readFileSync(__dirname + '/index.html', 'utf8');
const css = fs.readFileSync(__dirname + '/style.css', 'utf8');
function app(invoke = async () => ({}), listen = async () => () => {}, history = { request: null, events: [] }, storage = new Map()) {
  let active;
  const handlers = {};
  const elements = new Map();
  function el(id) {
    if (!elements.has(id)) elements.set(id, {
      id, attrs: {}, hidden: ['fusion', 'onshape'].includes(id), disabled: false, value: '', style: {}, textContent: '',
      classList: {
        values: new Set(),
        add(name) { this.values.add(name); },
        remove(name) { this.values.delete(name); },
        toggle(name, on) { if (on) this.values.add(name); else this.values.delete(name); },
        contains(name) { return this.values.has(name); },
      },
      addEventListener(type, fn) { this[type] = fn; },
      querySelector(s) { return el(id + s); },
      setAttribute(k, v) { this.attrs[k] = String(v); },
      removeAttribute(k) { delete this.attrs[k]; },
      prepend() {}, appendChild() {}, focus() { active = id; }, scrollIntoView() {},
    });
    return elements.get(id);
  }
  const context = vm.createContext({
    window: { __TAURI__: { core: { invoke: (cmd, args) => cmd === "onshape_history" ? Promise.resolve(history) : invoke(cmd, args) }, event: { listen } }, scrollTo() {} },
    document: { get activeElement() { return elements.get(active); },
      addEventListener(name, fn) {
        (handlers[name] ||= []).push(fn);
      },
      getElementById: el,
      querySelectorAll: selector => selector === '.screen' ? ['home', 'fusion', 'onshape'].map(el) : [],
      createElement: () => el(Symbol()),
    },
    localStorage: { getItem: key => storage.get(key), setItem: (key, value) => storage.set(key, value) },
    setInterval: () => 1, clearInterval, console,
  });
  vm.runInContext(fs.readFileSync(__dirname + '/app.js', 'utf8'), context);
  return { el, element: el, context, handlers, active: () => active, run: code => vm.runInContext(code, context) };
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
test('request events stay out of the interface', () => {
  const a = app();
  a.run("handleEvent({type:'request',count:42})");
  assert.equal(a.el('o-requests').textContent, '');
  assert.doesNotMatch(html, /id="o-requests"/);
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
  assert.equal(a.el('o-step-text').textContent, 'Stopped.');
  assert.equal(a.run('onshapeRunning'), false);
  assert.equal(a.el('o-run').hidden, false);
});
test('Stop failure restores the Stop button', async () => {
  const a = app(async cmd => { if (cmd === 'onshape_stop') throw Error('Try again'); return {}; });
  await a.el('o-stop').click();
  assert.equal(a.el('o-stop').disabled, false);
  assert.equal(a.el('o-step-text').textContent, 'Error: Try again');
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
  assert.equal(a.el('o-requests').textContent, '');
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
test('progress exposes a named bounded value and omits unknown values', () => {
  const h = app();
  vm.runInContext("setProgress($('o-run'), 3, 4, '3 of 4')", h.context);
  const bar = h.element('o-run.bar');
  assert.equal(bar.attrs.role, 'progressbar');
  assert.equal(bar.attrs['aria-valuenow'], '75');
  assert.equal(bar.attrs['aria-valuemax'], '100');
  assert.ok(bar.attrs['aria-label']);
  vm.runInContext("setProgress($('o-run'), 0, 0, 'Starting')", h.context);
  assert.equal(bar.attrs['aria-valuenow'], undefined);
});
test('navigation and run transitions focus visible controls', () => {
  const h = app();
  vm.runInContext("show('home')", h.context);
  assert.equal(h.active(), 'go-fusion');
  vm.runInContext("show('onshape'); beginRun(null)", h.context);
  assert.equal(h.active(), 'o-stop');
  vm.runInContext("endRun('done')", h.context);
  assert.equal(h.active(), 'o-open');
});
test('errors say Error in words', () => {
  const h = app();
  vm.runInContext("message($('o-message'), 'Unavailable', true)", h.context);
  assert.equal(h.element('o-message').textContent, 'Error: Unavailable');
  vm.runInContext("handleEvent({type: 'error', plain: 'Unavailable'})", h.context);
  assert.equal(h.element('o-step-text').textContent, 'Error: Unavailable');
});
test('dynamic feedback has live semantics and fields have explicit names', () => {
  for (const id of ['f-done', 'f-live', 'o-paused', 'o-step-text', 'o-forget-msg']) {
    assert.match(html, new RegExp('id="' + id + '"[^>]*role="status"'));
  }
  assert.match(html, /for="o-folder"/);
  assert.match(html, /id="o-links"[^>]*aria-describedby="o-links-hint"/);
});
function luminance(hex) {
  const rgb = hex.match(/\w\w/g).map(v => parseInt(v, 16) / 255).map(v => v <= .04045 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4);
  return rgb[0] * .2126 + rgb[1] * .7152 + rgb[2] * .0722;
}
test('theme text and waiting indicator meet contrast thresholds', () => {
  for (const block of css.matchAll(/:root\s*\{([^}]+)\}/g)) {
    const vars = Object.fromEntries([...block[1].matchAll(/--([\w-]+):\s*#([a-f0-9]{6})/g)].map(m => [m[1], m[2]]));
    const ratio = (a, b) => { const x = luminance(vars[a]), y = luminance(vars[b]); return (Math.max(x, y) + .05) / (Math.min(x, y) + .05); };
    assert.ok(ratio('accent', 'accent-text') >= 4.5, 'primary text');
    for (const bg of ['bg', 'panel']) for (const fg of ['text', 'muted', 'accent']) assert.ok(ratio(fg, bg) >= 4.5, fg + ' on ' + bg);
    assert.ok(ratio('navy', 'panel') >= 3, 'waiting dot');
  }
  assert.doesNotMatch(css, /opacity:\s*\.25/);
});
test('large text can wrap folder, progress and status rows', () => {
  for (const selector of ['.folder-row', '.progress', '.row']) {
    assert.ok(css.includes(selector + ' { flex-wrap: wrap; }'), selector);
  }
  assert.match(css, /\.folder-row input \{[^}]*min-width: 0/);
  assert.match(css, /overflow-wrap: anywhere/);
});

test('Escape returns home and leaves the export running', () => {
  const h = app();
  vm.runInContext("show('onshape'); beginRun(null)", h.context);
  h.element('home').hidden = true;
  let prevented = false;
  h.handlers.keydown[0]({ key: 'Escape', preventDefault() { prevented = true; } });
  assert.ok(prevented);
  assert.equal(h.active(), 'go-onshape');
  assert.equal(h.handlers.keydown.length, 1);
  assert.equal(vm.runInContext('onshapeRunning', h.context), true);
});

test('page focus follows navigation and background completion keeps home focus', () => {
  const a = app();
  a.run("show('onshape')");
  assert.equal(a.el('home').hidden, true);
  assert.equal(a.el('onshape').hidden, false);
  assert.equal(a.active(), 'onshape[data-back]');
  a.run('beginRun(null)');
  assert.equal(a.active(), 'o-stop');
  a.run("show('home'); endRun('done')");
  assert.equal(a.active(), 'go-onshape');
  assert.equal(a.el('onshape').hidden, true);
});

for (const links of ['', 'https://example.com/foo']) {
  test('rejected links keep the form and typed text: ' + (links ? 'bad' : 'empty'), async () => {
    const a = app(async cmd => {
      if (cmd === 'onshape_start') throw Error('Check the document link.');
      return {};
    });
    a.el('o-links').value = links;
    await a.run("startOnshape({links:[$('o-links').value],outputDir:'/exports'})");
    assert.equal(a.el('o-form').hidden, false);
    assert.equal(a.el('o-run').hidden, true);
    assert.equal(a.el('o-links').value, links);
    assert.equal(a.el('o-message').textContent, 'Error: Check the document link.');
    assert.equal(a.run('onshapeRunning'), false);
  });
}
test('webview enables zoom shortcuts', () => {
  const config = JSON.parse(fs.readFileSync(__dirname + '/../app/tauri.conf.json', 'utf8'));
  assert.equal(config.app.windows[0].zoomHotkeysEnabled, true);
});
test('folder control stays on one line and exposes the full path on focus', () => {
  const a = app();
  a.el('o-folder').value = '/exports/a long folder/designs';
  a.run('updateFolderText()');
  assert.equal(a.el('o-folder').title, a.el('o-folder').value);
  assert.equal(a.el('o-folder-full').textContent, a.el('o-folder').value);
  assert.match(html, /aria-describedby="o-folder-full"/);
  assert.match(css, /\.folder-row button \{[^}]*white-space: nowrap/);
  assert.match(css, /\.field:focus-within \.folder-full \{ display: block/);
});
test('sign-in wait hides animated progress until export progress arrives', () => {
  const a = app();
  a.run("beginRun(null); handleEvent({type:'sign_in_needed'})");
  assert.equal(a.el('o-run.progress').hidden, true);
  a.run("handleEvent({type:'request',count:12})");
  assert.equal(a.el('o-run.progress').hidden, true);
  a.run("handleEvent({type:'progress',n:1,total:2})");
  assert.equal(a.el('o-run.progress').hidden, false);
});
test('stopping mentions kept files only when a file was saved', () => {
  const a = app();
  a.run("beginRun(null); endRun('canceled', 'Stopped. The documents saved so far are kept.')");
  assert.equal(a.el('o-step-text').textContent, 'Stopped.');
  a.run("beginRun(null); handleEvent({type:'saved',path:'/exports/part.step'}); endRun('canceled')");
  assert.equal(a.el('o-step-text').textContent, 'Stopped. The documents saved so far are kept.');
});
test('forget sign-in feedback has its own spaced line', () => {
  assert.match(css, /#o-forget-msg:not\(:empty\) \{[^}]*display: block;[^}]*margin-top: 8px/);
});
test('Escape in a text field preserves the page and draft', () => {
  const a = app();
  a.run("show('onshape')");
  a.el('o-links').value = 'unfinished link';
  a.handlers.keydown[0]({key:'Escape', target:{closest: () => a.el('o-links')},
    preventDefault() { assert.fail('Escape in text must stay in the field'); }});
  assert.equal(a.el('onshape').hidden, false);
  assert.equal(a.el('o-links').value, 'unfinished link');
});

test('installer metadata is shared across desktop bundles', () => {
  const { bundle } = JSON.parse(fs.readFileSync(__dirname + '/../app/tauri.conf.json', 'utf8'));
  assert.equal(bundle.publisher, 'CAD Lifeboat contributors');
  assert.equal(bundle.copyright, '(c) 2026 contributors');
  assert.equal(bundle.macOS.minimumSystemVersion, '11.0');
  assert.ok(bundle.targets.includes('deb'));
  assert.ok(bundle.targets.includes('appimage'));
});

test('per-user installer uses plain wording and an optional desktop shortcut', () => {
  const { nsis } = JSON.parse(fs.readFileSync(__dirname + '/../app/tauri.conf.json', 'utf8')).bundle.windows;
  assert.equal(nsis.installMode, 'currentUser');
  assert.deepEqual(nsis.languages, ['English']);
  assert.equal(nsis.installerHooks, 'installer/hooks.nsh');
  const hooks = fs.readFileSync(__dirname + '/../app/' + nsis.installerHooks, 'utf8');
  assert.match(hooks, /!define MUI_WELCOMEPAGE_TEXT "This installs CAD Lifeboat for your Windows account\./);
  assert.match(hooks, /!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED/);
  assert.doesNotMatch(hooks, /RequestExecutionLevel admin/);
});


test('Command zoom shortcuts change the webview and reset the session level', () => {
  const calls = [];
  const a = app(async (cmd, args) => { if (cmd === 'set_zoom') calls.push(args.scale); return {}; });
  for (const key of ['=', '+', '-', '0']) {
    let prevented = false;
    a.handlers.keydown[0]({key, metaKey:true, preventDefault() { prevented = true; }});
    assert.ok(prevented);
  }
  assert.deepEqual(calls, [1.1, 1.2, 1.1, 1]);
  const rust = fs.readFileSync(__dirname + '/../app/src/main.rs', 'utf8');
  assert.match(rust, /window\.set_zoom\(scale\)/);
  assert.match(rust, /generate_handler!\[[\s\S]*set_zoom,/);
});

test('stopping before counted progress hides the bar and later progress keeps it', () => {
  const a = app();
  a.run("beginRun(null); endRun('canceled')");
  assert.equal(a.el('o-run.progress').hidden, true);
  a.run("beginRun(null); handleEvent({type:'progress',n:1,total:2}); endRun('canceled')");
  assert.equal(a.el('o-run.progress').hidden, false);
});

test('run failures share form error colour and alert semantics and clear on retry', async () => {
  const a = app(async cmd => { if (cmd === 'onshape_stop') throw Error('Unavailable'); return {}; });
  for (const code of ["handleEvent({type:'error',plain:'Unavailable'})", "endRun('failed', 'Unavailable')"]) {
    a.run(code);
    assert.ok(a.el('o-step-text').classList.contains('error'));
    assert.equal(a.el('o-step-text').attrs.role, 'alert');
  }
  await a.el('o-stop').click();
  assert.ok(a.el('o-step-text').classList.contains('error'));
  a.run('beginRun(null)');
  assert.equal(a.el('o-step-text').classList.contains('error'), false);
  assert.equal(a.el('o-step-text').attrs.role, 'status');
  assert.match(css, /\.step-text\.error \{ color: var\(--accent\)/);
});

test('home Tab boundaries keep focus on a visible card in both directions', () => {
  const a = app();
  for (const shiftKey of [false, true]) {
    a.el(shiftKey ? 'go-fusion' : 'go-onshape').focus();
    let prevented = false;
    a.handlers.keydown[0]({key:'Tab', shiftKey, preventDefault() { prevented = true; }});
    assert.ok(prevented);
    assert.equal(a.active(), shiftKey ? 'go-onshape' : 'go-fusion');
  }
  assert.match(css, /(?:^|\n):focus-visible \{ outline: 2px solid var\(--focus\)/);
});

test('directory page uses the native Install caption', () => {
  const hooks = fs.readFileSync(__dirname + '/../app/installer/hooks.nsh', 'utf8');
  assert.match(hooks, /^Function \.onVerifyInstDir\r?$/m);
  assert.match(hooks, /GetDlgItem \$0 \$HWNDPARENT 1/);
  assert.match(hooks, /SendMessage \$0 \$\{WM_SETTEXT\} 0 "STR:\$\(\^InstallBtn\)"/);
  assert.match(hooks, /!define MUI_DIRECTORYPAGE_TEXT_TOP "[^"]*Click Install/);
  assert.doesNotMatch(hooks, /CreateTimer/);
});
test('a new export clears the forget-sign-in result', async () => {
  const a = app(cmd => cmd === 'onshape_start' ? new Promise(() => {}) : Promise.resolve({}));
  a.el('o-forget-msg').textContent = 'Done. Onshape will ask you to sign in next time.';
  a.run("startOnshape({outputDir:'/exports'})");
  await a.run("eventsReady");
  await new Promise(setImmediate);
  assert.equal(a.el('o-forget-msg').textContent, '');
});

test('pace defaults to normal and sends the selected slower pace', async () => {
  const requests = [];
  const a = app(async (cmd, args) => { if (cmd === 'onshape_start') requests.push(args); return {}; });
  assert.match(html, /value="normal" selected/);
  assert.equal(a.el('o-pace').value, 'normal');
  await a.el('o-form').submit({ preventDefault() {} });
  await a.run('eventsReady');
  await new Promise(setImmediate);
  assert.equal(requests[0].slow, false);
  a.run("endRun('done')");
  a.el('o-pace').value = 'slow';
  a.el('o-form').submit({ preventDefault() {} });
  await new Promise(setImmediate);
  assert.equal(requests[1].slow, true);
});

test('pace is remembered across reloads', () => {
  const storage = new Map();
  const a = app(undefined, undefined, undefined, storage);
  a.el('o-pace').value = 'slow';
  a.el('o-pace').change();
  const b = app(undefined, undefined, undefined, storage);
  assert.equal(b.el('o-pace').value, 'slow');
});
