'use strict';
const { test } = require('node:test');
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const html = fs.readFileSync(__dirname + '/index.html', 'utf8');
const { listenLocally } = require('./test-helpers.cjs');
const css = fs.readFileSync(__dirname + '/style.css', 'utf8');
function app(invoke = async () => ({}), listen = async () => () => {}, history = { request: null, events: [] }, storage = new Map()) {
  let active;
  const timers = new Map();
  let timerId = 0;
  const handlers = {};
  const elements = new Map();
  function el(id) {
    if (!elements.has(id)) elements.set(id, {
      id, attrs: {}, hidden: ['fusion', 'onshape', 'check'].includes(id), disabled: false, value: '', style: {}, textContent: '',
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
      get parentNode() { return el(String(id) + '^'); },
      append(...nodes) { this.children = [...(this.children || []), ...nodes]; },
      replaceChildren(...nodes) { this.children = nodes; },
      prepend() {}, appendChild(node) { this.append(node); return node; }, focus() { active = id; }, scrollIntoView() {},
    });
    return elements.get(id);
  }
  const context = vm.createContext({
    window: { __TAURI__: { core: { invoke: (cmd, args) => cmd === "onshape_history" ? Promise.resolve(history)
      // The real command answers with a path; most tests do not name one.
      : cmd === 'default_folder' ? Promise.resolve(invoke(cmd, args)).then(folder => typeof folder === 'string' ? folder : '') : invoke(cmd, args) }, event: { listen } }, scrollTo() {}, addEventListener(type, fn) { this['on' + type] = fn; } },
    document: { get activeElement() { return elements.get(active); },
      addEventListener(name, fn) {
        (handlers[name] ||= []).push(fn);
      },
      getElementById: el,
      querySelectorAll: selector => selector === '.screen' ? ['home', 'fusion', 'onshape', 'check'].map(el) : [],
      createElement: () => el(Symbol()),
    },
    navigator: { clipboard: { writeText: async text => { el("clipboard").textContent = text; } } },
    localStorage: { getItem: key => storage.get(key), setItem: (key, value) => storage.set(key, value), removeItem: key => storage.delete(key) },
    setTimeout: (fn, ms) => { const id = ++timerId; timers.set(id, { fn, ms }); return id; },
    clearTimeout: id => timers.delete(id),
    setInterval: () => 1, clearInterval, console,
  });
  vm.runInContext(fs.readFileSync(__dirname + '/app.js', 'utf8'), context);
  vm.runInContext(fs.readFileSync(__dirname + '/fusion-run.js', 'utf8'), context);
  vm.runInContext(fs.readFileSync(__dirname + '/fusion-export.js', 'utf8'), context);
  vm.runInContext(fs.readFileSync(__dirname + '/run.js', 'utf8'), context);
  vm.runInContext(fs.readFileSync(__dirname + '/options.js', 'utf8'), context);
  vm.runInContext(fs.readFileSync(__dirname + '/check.js', 'utf8'), context);
  return { timers, el, element: el, context, handlers, active: () => active, run: code => vm.runInContext(code, context) };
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
test('the folders box shows what the output folder had, and is sent only when the person changes it', async () => {
  const requests = [];
  const a = app(async (cmd, args) => {
    if (cmd === 'onshape_start') requests.push(plain(args));
    if (cmd === 'onshape_folders') return args.outputDir !== '/old';
    if (cmd === 'choose_folder') return '/old';
    return {};
  });
  assert.match(html, /id="o-folders" type="checkbox" checked/);
  await a.run('eventsReady');
  a.el('o-folder').value = '/new';
  a.el('o-links').value = 'https://a';
  await a.run('showFolders()');
  assert.equal(a.el('o-folders').checked, true);
  await a.el('o-choose').click();
  assert.equal(a.el('o-folders').checked, false);
  a.el('o-form').submit({ preventDefault() {} });
  await new Promise(setImmediate);
  assert.equal('folders' in requests[0], false);
  a.run("handleEvent({type:'ended', state:'done'})");
  a.el('o-folders').checked = true;
  a.el('o-folders').change();
  a.el('o-form').submit({ preventDefault() {} });
  await new Promise(setImmediate);
  assert.equal(requests[1].folders, true);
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
  assert.equal(a.el('o-step-text').textContent, 'Cancelled. Choose Resume to carry on.');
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
    request: { documents: ['document'], output_dir: '/exports', step: true, drawings: false },
    events: [
      { sequence: 1, output_dir: '/exports', event: { type: 'started' } },
      { sequence: 20000, event: { type: 'request', count: 19999 } },
      { sequence: 20001, event: { type: 'ended', state: 'canceled' } },
    ],
  };
  const a = app(undefined, undefined, history);
  await a.run('eventsReady');
  assert.equal(a.run('lastRequest.outputDir'), '/exports');
  assert.equal(a.run('lastRequest.drawings'), false);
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
  assert.equal(h.active(), 'o-result-title');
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
    for (const bg of ['bg', 'panel', 'ok-bg', 'warn-bg', 'info-bg']) {
      for (const fg of ['text', 'muted']) assert.ok(ratio(fg, bg) >= 4.5, fg + ' on ' + bg);
      assert.ok(ratio('focus', bg) >= 3, 'focus on ' + bg);
    }
    for (const [fg, bg] of [['navy', 'panel'], ['ok', 'panel'], ['ok', 'bg'], ['warn', 'panel'], ['warn', 'warn-bg']]) {
      assert.ok(ratio(fg, bg) >= 4.5, fg + ' on ' + bg);
    }
    for (const bg of ['bg', 'panel']) assert.ok(ratio('control-border', bg) >= 3, 'control border on ' + bg);
    assert.ok(ratio('navy', 'line') >= 3, 'progress fill');
  }
  assert.doesNotMatch(css, /opacity:\s*\.25/);
});
test('large text can wrap folder, progress and status rows', () => {
  for (const selector of ['.progress', '.row']) {
    assert.ok(css.includes(selector + ' { flex-wrap: wrap; }'), selector);
  }
  assert.match(css, /\.save-into \{[^}]*flex-wrap: wrap/);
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
  assert.equal(a.active(), 'onshapeh1, h2');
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
test('Save into shows the folder name large, its whole path under it, and the name again beside Start', () => {
  const a = app();
  for (const [path, name] of [['/exports/a long folder/LifeBoat_Lego', 'LifeBoat_Lego'], ['C:\\Users\\me\\Designs\\', 'Designs'],
    ['/Volumes/Backup', 'Backup'], ['E:\\', 'E:\\'], ['/', '/']]) {
    for (const page of ['o', 'f']) {
      a.el(page + '-folder').value = path;
      a.run(`showFolder('${page}')`);
      assert.equal(a.el(page + '-folder-name').textContent, name);
      assert.equal(a.el(page + '-folder-full').textContent, path);
      assert.equal(a.el(page + '-into').textContent, 'Saves into ' + name);
    }
  }
  a.el('f-folder').value = '';
  a.run("showFolder('f')");
  assert.equal(a.el('f-folder-name').textContent, 'No folder chosen yet');
  assert.equal(a.el('f-into').textContent, '');
  assert.match(css, /\.folder-full \{ overflow-wrap: anywhere; \}/);
});
test('each export page has one button that picks a folder, and Save into comes first in its card', () => {
  for (const [id, page, card] of [['onshape', 'o', 'class="panel form o-first"'], ['fusion', 'f', 'id="f-export"']]) {
    const section = html.split('<section id="' + id + '"')[1].split('</section>')[0];
    const picks = [...section.matchAll(/<button\b[^>]*>([^<]*)<\/button>/g)].map(m => m[1]).filter(text => /choose (where|folder|the backup)|folder…|change/i.test(text));
    assert.deepEqual(picks, ['Choose where to save…']);
    const first = section.slice(section.indexOf(card));
    assert.ok(first.indexOf('id="' + page + '-into-label"') < first.search(/<(button|input|textarea|select)\b/));
    assert.doesNotMatch(section, /id="c-choose"/);
  }
});
test('Check a saved backup is its own page behind a link on Home and on the Onshape page', () => {
  const a = app();
  for (const link of ['go-check', 'o-check']) {
    assert.match(html, new RegExp('id="' + link + '" class="link" type="button">Check a saved backup<'));
    a.el(link).click();
    assert.equal(a.el('check').hidden, false);
    assert.equal(a.el('onshape').hidden, true);
    a.run("show('home')");
    assert.equal(a.active(), 'go-check');
  }
});
test('the export makes the suggested folder, and only that one', async () => {
  const sent = [];
  const a = app(async (cmd, args) => {
    if (cmd === 'onshape_available') return true;
    if (cmd === 'default_folder') return '/home/me/Documents/Lifeboat/Onshape';
    if (cmd === 'choose_folder') return '/home/me/Designs';
    if (cmd === 'onshape_start') { sent.push(plain(args)); throw Error('The folder "' + args.outputDir + '" is not there. Choose another folder.'); }
    return {};
  });
  await a.run('eventsReady');
  a.run("show('onshape')");
  await a.run('onshapeOpen()');
  // A new user who changes nothing.
  a.el('o-all').checked = true;
  await a.run('startOnshape(formRequest(true))');
  assert.equal(sent[0].createFolder, true);
  assert.equal(sent[0].outputDir, '/home/me/Documents/Lifeboat/Onshape');
  // The same export going on later needs what it saved.
  await a.run('startOnshape(lastRequest)');
  assert.equal('createFolder' in sent[1], false);
  // What went wrong stands above and at Save into, where the button is.
  assert.match(a.el('o-message').textContent, /Lifeboat\/Onshape" is not there/);
  assert.match(a.el('o-folder-message').textContent, /Lifeboat\/Onshape" is not there/);
  assert.equal(a.el('o-folder-message').hidden, false);
  assert.equal(a.active(), 'o-choose');
  await a.el('o-choose').click();
  assert.equal(a.el('o-folder-message').hidden, true);
  assert.equal(a.el('o-message').textContent, '');
  await a.run('startOnshape(formRequest(true))');
  assert.equal('createFolder' in sent[2], false);
  assert.equal(sent[2].outputDir, '/home/me/Designs');
});
test('the chosen folder is still there after the app was closed, also one from 0.2.0', async () => {
  const fresh = async stored => {
    const sent = [];
    const a = app(async (cmd, args) => {
      if (cmd === 'onshape_available') return true;
      if (cmd === 'default_folder') return '/home/me/Documents/Lifeboat/Onshape';
      if (cmd === 'choose_folder') return '/home/me/Designs';
      if (cmd === 'onshape_start') { sent.push(plain(args)); return null; }
      return {};
    });
    for (const [key, value] of Object.entries(stored)) a.run('localStorage.setItem(' + JSON.stringify(key) + ',' + JSON.stringify(value) + ')');
    await a.run('onshapeOpen()');
    return { a, sent };
  };
  const first = (await fresh({})).a;
  await first.el('o-choose').click();
  const kept = first.run("localStorage.getItem('onshape-folder')");
  assert.equal(kept, '/home/me/Designs');
  const next = (await fresh({ 'onshape-folder': kept })).a;
  assert.equal(next.el('o-folder').value, '/home/me/Designs');
  assert.equal(next.el('o-into').textContent, 'Saves into Designs');
  // 0.2.0 kept the requests of its exports, the newest last.
  const request = outputDir => ({ links: ['https://cad.onshape.com/documents/' + 'a'.repeat(24)], outputDir, step: true, drawings: true, slow: false, waitForAllowance: true });
  const old = await fresh({ 'onshape-requests': JSON.stringify([request('/old'), request('/home/me/Backup')]) });
  assert.equal(old.a.el('o-folder').value, '/home/me/Backup');
  await old.a.run('startOnshape(formRequest(true))');
  assert.equal(old.sent[0].outputDir, '/home/me/Backup');
  assert.equal('createFolder' in old.sent[0], false);
  // The suggested folder is still made when it is the one kept, and damaged data counts as nothing.
  const same = await fresh({ 'onshape-folder': '/home/me/Documents/Lifeboat/Onshape' });
  await same.a.run('startOnshape(formRequest(true))');
  assert.equal(same.sent[0].createFolder, true);
  assert.equal((await fresh({ 'onshape-requests': '{' })).a.el('o-folder').value, '/home/me/Documents/Lifeboat/Onshape');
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
  a.run("beginRun(null); endRun('canceled', 'Cancelled. Your saved documents are still in the folder. Choose Resume to carry on.')");
  assert.equal(a.el('o-step-text').textContent, 'Cancelled. Choose Resume to carry on.');
  a.run("beginRun(null); handleEvent({type:'saved',path:'/exports/part.step'}); endRun('canceled')");
  assert.equal(a.el('o-step-text').textContent, 'Cancelled. Your saved documents are still in the folder. Choose Resume to carry on.');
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
  assert.equal(bundle.copyright, '(c) 2026 The CAD Lifeboat contributors');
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

test('home Tab boundaries allow native navigation in both directions', () => {
  const a = app();
  for (const shiftKey of [false, true]) {
    a.el(shiftKey ? 'go-fusion' : 'go-onshape').focus();
    let prevented = false;
    a.handlers.keydown[0]({key:'Tab', shiftKey, preventDefault() { prevented = true; }});
    assert.equal(prevented, false);
    assert.equal(a.active(), shiftKey ? 'go-fusion' : 'go-onshape');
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

// ---- Added coverage: message(), halts, Fusion offer, folder defaults, button states ----
const plain = v => JSON.parse(JSON.stringify(v));
const ISO = '2026-12-08T10:30:00Z';
const local = new Date(ISO).toLocaleString();

test('message() turns every ISO time in the text into local time', () => {
  const a = app();
  a.run("message($('o-message'), 'Allowance used up. Try again after 2026-12-08T10:30:00Z, or on 2026-12-09T01:02:03Z.')");
  const text = a.el('o-message').textContent;
  assert.ok(text.includes('after ' + local + ','));
  assert.ok(text.includes('on ' + new Date('2026-12-09T01:02:03Z').toLocaleString() + '.'));
  assert.doesNotMatch(text, /T\d\d:\d\d:\d\dZ/);
});
test('message() kinds set text, role and classes; empty text clears', () => {
  const a = app();
  const m = a.el('o-message');
  a.run("message($('o-message'), 'Saved', 'ok')");
  assert.equal(m.textContent, 'Saved');
  assert.ok(m.classList.contains('ok'));
  assert.equal(m.classList.contains('error'), false);
  assert.equal(m.attrs.role, 'status');
  a.run("message($('o-message'), 'Bad', 'error')");
  assert.equal(m.textContent, 'Error: Bad');
  assert.ok(m.classList.contains('error'));
  assert.equal(m.classList.contains('ok'), false);
  assert.equal(m.attrs.role, 'alert');
  a.run("message($('o-message'), '', true)");
  assert.equal(m.textContent, '');
  a.run("message($('o-message'), undefined)");
  assert.equal(m.textContent, '');
  assert.equal(m.attrs.role, 'status');
});
test('message() leaves text without a time alone', () => {
  const a = app();
  a.run("message($('o-message'), 'Not a time: 2026-12-08 10:30')");
  assert.equal(a.el('o-message').textContent, 'Not a time: 2026-12-08 10:30');
});

test('pause banner shows the local clock time and hides on resume or progress', () => {
  const a = app();
  a.run("beginRun(null); handleEvent({type:'paused', until:'" + ISO + "'})");
  const shown = a.el('o-paused');
  assert.equal(shown.hidden, false);
  const clock = new Date(ISO).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
  assert.equal(shown.textContent, 'Onshape asked CAD Lifeboat to slow down. Paused until ' + clock + '; CAD Lifeboat carries on by itself.');
  a.run("handleEvent({type:'resumed'})");
  assert.equal(shown.hidden, true);
  a.run("handleEvent({type:'paused', until:'" + ISO + "'}); handleEvent({type:'progress', n:1, total:3})");
  assert.equal(shown.hidden, true);
  assert.equal(a.run("clock('not a time')"), 'not a time');
});

test('halted and limit messages reach the run panel with local times and the Resume button', () => {
  const a = app();
  const text = 'Onshape allowance is used up. CAD Lifeboat stopped. You can continue after ' + ISO + '.';
  a.run("beginRun(null); handleEvent({type:'ended', state:'failed', message:" + JSON.stringify(text) + "})");
  const step = a.el('o-step-text');
  assert.equal(step.textContent, 'Error: Onshape allowance is used up. CAD Lifeboat stopped. You can continue after ' + local + '.');
  assert.equal(step.attrs.role, 'alert');
  assert.equal(a.run('onshapeRunning'), false);
  assert.equal(a.el('o-stop').hidden, true);
  assert.equal(a.el('o-open').hidden, false);
  assert.equal(a.el('o-again').hidden, false);
  assert.equal(a.el('o-job').hidden, true);
  assert.equal(a.el('o-run.bar').attrs['aria-valuetext'], 'Failed');
  assert.equal(a.el('o-run.bar').attrs['aria-valuenow'], undefined);
  // Without a request to repeat (a job from another program) there is nothing to resume.
  assert.equal(a.el('o-resume').hidden, true);
  a.run("lastRequest = {outputDir:'/x'}; beginRun(null); endRun('failed', 'Limit reached')");
  assert.equal(a.el('o-resume').hidden, false);
  assert.equal(a.el('o-step-text').textContent, 'Error: Limit reached');
  a.run("beginRun(null); endRun('failed')");
  assert.equal(a.el('o-step-text').textContent, 'Error: The export failed. Check lifeboat-onshape.log in the output folder before trying again.');
});

test('a notice about more than 200 items is shown as step text with no error styling', () => {
  const a = app();
  const notice = 'This folder has more than 200 items. CAD Lifeboat exports the first 200; run it again for the rest.';
  a.run("beginRun(null); handleEvent({type:'step', text:" + JSON.stringify(notice) + "})");
  assert.equal(a.el('o-step-text').textContent, notice);
  assert.equal(a.el('o-step-text').classList.contains('error'), false);
  assert.equal(a.el('o-step-text').attrs.role, 'status');
  a.run("endRun('done', " + JSON.stringify(notice) + ")");
  assert.equal(a.el('o-step-text').textContent, notice);
  assert.equal(a.el('o-resume').hidden, true);
});

test('finished export reports the number of Part Studios saved', () => {
  const a = app();
  a.run("beginRun(null); handleEvent({type:'saved', path:'C:\\\\out\\\\a.onshape-bundle'}); handleEvent({type:'saved', path:'/out/a.step'}); endRun('done')");
  assert.equal(a.el('o-step-text').textContent, 'Saved 1 Part Studio. Open the folder to see your files or choose Export more.');
  assert.equal(a.el('o-run.bar').attrs['aria-valuetext'], 'Complete');
  a.run("beginRun(null); handleEvent({type:'saved', path:'/o/a.onshape-bundle'}); handleEvent({type:'saved', path:'/o/b.ONSHAPE-BUNDLE'}); endRun('done')");
  assert.equal(a.el('o-step-text').textContent, 'Saved 2 Part Studios. Open the folder to see your files or choose Export more.');
  a.run("beginRun(null); endRun('done')");
  assert.equal(a.el('o-step-text').textContent, 'Saved 0 Part Studios. Open the folder to see your files or choose Export more.');
});

test('a Part Studio with only sketches is listed as skipped', () => {
  const a = app();
  const added = [];
  a.el('o-saved').prepend = li => added.push(li);
  a.run("handleEvent({type:'no_step', part_studio:'Sketches'})");
  assert.equal(added[0].textContent, 'Sketches: only sketches, so no STEP file');
  assert.equal(added[0].className, 'skip');
});

test('a job from another program shows who asked, its progress, and ends on a terminal state', () => {
  const a = app();
  a.run("receiveEvent({job:'j', requester:'Other tool', output_dir:'/jobs', event:{type:'job_status', status:{state:'running', message:'Working', progress:{done:1,total:4}, paused_until:'" + ISO + "', saved:['/jobs/a.onshape-bundle','/jobs/b.step']}}})");
  assert.equal(a.el('o-job').textContent, 'Exporting for Other tool.');
  assert.equal(a.el('o-job').hidden, false);
  assert.equal(a.el('onshape').hidden, false);
  assert.equal(a.el('o-step-text').textContent, 'Working');
  assert.equal(a.el('o-run.progress-text').textContent, '1 of 4 items');
  assert.equal(a.el('o-paused').hidden, false);
  assert.match(a.el('o-paused').textContent, /^Onshape asked CAD Lifeboat to slow down\. Paused until /);
  assert.equal(a.run('onshapeSaved'), 1);
  assert.equal(a.run('runFolder'), '/jobs');
  a.run("receiveEvent({job:'j', event:{type:'job_status', status:{state:'failed', message:'Allowance used up', saved:[]}}})");
  assert.equal(a.el('o-paused').hidden, true);
  assert.equal(a.run('onshapeRunning'), false);
  assert.equal(a.el('o-step-text').textContent, 'Error: Allowance used up');
  a.run("beginRun({})");
  assert.equal(a.el('o-job').textContent, 'Exporting for another program on this computer.');
});

function fusionStatus(over = {}) {
  return {
    supported: true, installed: null, offer: { source: 'latest', version: '1.2.0' },
    plan: { action: 'install' }, agent: { busy: false, state: 'stopped' }, ...over,
  };
}
async function openFusion(status, throws) {
  const calls = [];
  const a = app(async (cmd, args) => {
    calls.push([cmd, args]);
    if (cmd === 'fusion_status') { if (throws) throw throws; return status; }
    return {};
  });
  a.run("show('fusion')");
  await new Promise(setImmediate);
  return { a, calls };
}

test('Fusion offer text names where the add-in comes from', async () => {
  for (const [source, words] of [['latest', 'latest release'], ['older', 'older release'], ['built_in', 'built into CAD Lifeboat']]) {
    const { a, calls } = await openFusion(fusionStatus({ offer: { source, version: '1.2.0' } }));
    assert.equal(a.el('f-offer').textContent, '1.2.0 (' + words + ')');
    assert.deepEqual(plain(calls.find(c => c[0] === 'fusion_status')), ['fusion_status', { checkOnline: true }]);
  }
});

test('Fusion note shows only when the offer has one', async () => {
  let r = await openFusion(fusionStatus({ offer: { source: 'older', version: '1.0.0', note: 'The latest release could not be reached.' } }));
  assert.equal(r.a.el('f-note').textContent, 'The latest release could not be reached.');
  assert.equal(r.a.el('f-note').hidden, false);
  r = await openFusion(fusionStatus());
  assert.equal(r.a.el('f-note').hidden, true);
});

test('Fusion installed line covers not installed, version known and unknown', async () => {
  let r = await openFusion(fusionStatus());
  assert.equal(r.a.el('f-installed').textContent, 'Not installed. Click Install to get started.');
  r = await openFusion(fusionStatus({ installed: { version: '1.1.0' } }));
  assert.equal(r.a.el('f-installed').textContent, 'Fusion Bulk Export 1.1.0');
  r = await openFusion(fusionStatus({ installed: {} }));
  assert.equal(r.a.el('f-installed').textContent, 'Fusion Bulk Export (version unknown)');
});

test('Fusion install button follows the plan', async () => {
  let { a } = await openFusion(fusionStatus());
  assert.equal(a.el('f-install').textContent, 'Install');
  assert.equal(a.el('f-install').disabled, false);
  assert.equal(a.el('f-install').hidden, false);
  assert.equal(a.el('f-steps').hidden, true);

  ({ a } = await openFusion(fusionStatus({ installed: { version: '1.0.0' }, plan: { action: 'update' } })));
  assert.equal(a.el('f-install').textContent, 'Update to 1.2.0');
  assert.equal(a.el('f-install').disabled, false);

  ({ a } = await openFusion(fusionStatus({ installed: { version: '1.2.0' }, plan: { action: 'up_to_date' } })));
  assert.equal(a.el('f-install').hidden, true);
  assert.equal(a.el('f-message').textContent, '✓ Fusion has the available version (1.2.0).');
  assert.ok(a.el('f-message').classList.contains('ok'));
  assert.equal(a.el('f-steps').hidden, false);

  ({ a } = await openFusion(fusionStatus({ installed: { version: '2.0.0' }, plan: { action: 'installed_is_newer', installed: '2.0.0' } })));
  assert.equal(a.el('f-install').hidden, true);
  assert.equal(a.el('f-message').textContent, '✓ Fusion already has a newer version (2.0.0) than the available copy (1.2.0), so it is kept.');
  assert.equal(a.el('f-steps').hidden, false);

  ({ a } = await openFusion(fusionStatus({ plan: { action: 'developer_link' } })));
  assert.equal(a.el('f-install').hidden, true);
  assert.match(a.el('f-message').textContent, /linked to a developer's copy/);
  assert.equal(a.el('f-steps').hidden, true);
});

test('Fusion busy exporting disables the button and says why', async () => {
  const { a } = await openFusion(fusionStatus({ plan: { action: 'update' }, installed: { version: '1.0.0' }, agent: { busy: true } }));
  assert.equal(a.el('f-install').disabled, true);
  assert.equal(a.el('f-message').textContent, 'Fusion is exporting right now. Update after the export has finished.');
});

test('Fusion unsupported shows the unsupported panel; a status error shows as an error', async () => {
  let r = await openFusion(fusionStatus({ supported: false }));
  assert.equal(r.a.el('fusion-unsupported').hidden, false);
  assert.equal(r.a.el('fusion-main').hidden, true);
  r = await openFusion(null, Error('No answer'));
  assert.equal(r.a.el('f-message').textContent, 'Error: Error: No answer');
  assert.equal(r.a.el('f-install').disabled, true);
  assert.equal(r.a.el('f-offer').textContent, 'Checking…');
});

test('Fusion install shows the result, notes a kept older version and re-enables on failure', async () => {
  const run = async (result) => {
    const a = app(async cmd => {
      if (cmd === 'fusion_install') { if (result instanceof Error) throw result; return result; }
      if (cmd === 'fusion_agent') return { state: 'stopped' };
      return {};
    });
    a.lines = [];
    a.el('f-done').appendChild = line => a.lines.push(line);
    await a.el('f-install').click();
    return a;
  };
  let a = await run({ version: '1.2.0', previous: '1.0.0', restart_fusion: true });
  assert.equal(a.el('f-installed').textContent, 'Fusion Bulk Export 1.2.0');
  assert.equal(a.el('f-done').hidden, false);
  assert.equal(a.el('f-install').hidden, true);
  assert.equal(a.el('f-progress').hidden, true);
  assert.match(a.el('f-step-open').innerHTML, /Quit Fusion and open it again/);
  assert.equal(a.run('fusionBusy'), false);
  a = await run({ version: '1.2.0', restart_fusion: false });
  assert.equal(a.el('f-step-open').innerHTML, 'Open Fusion.');
  assert.equal(a.lines.some(line => /could not download/.test(line.textContent)), false);
  a = await run({ version: '1.1.0', restart_fusion: false, built_in_instead: true });
  assert.ok(a.lines.some(line => /could not download the newest version/.test(line.textContent)));
  a = await run(Error('Disk full'));
  assert.equal(a.el('f-message').textContent, 'Error: Error: Disk full');
  assert.equal(a.el('f-install').disabled, false);
  assert.equal(a.el('f-progress').hidden, true);
});

test('Fusion progress events describe download, check and install phases', async () => {
  let handler;
  const a = app(async cmd => cmd === 'fusion_install' ? new Promise(() => {}) : {}, async (name, fn) => { if (name === 'fusion-progress') handler = p => fn({ payload: p }); return () => {}; });
  a.el('f-install').click();
  await new Promise(setImmediate);
  const text = () => a.el('f-progress.progress-text').textContent;
  handler({ phase: 'download', done: 512, total: 2097152 });
  assert.equal(text(), 'Downloading 1 KB of 2.0 MB');
  handler({ phase: 'download', done: 2048, total: 0 });
  assert.equal(text(), 'Downloading 2 KB');
  handler({ phase: 'check' });
  assert.equal(text(), 'Checking the download…');
  handler({ phase: 'install', done: 2, total: 7 });
  assert.equal(text(), 'Installing file 2 of 7');
  handler({ phase: 'install', done: 1, total: 0 });
  assert.equal(text(), 'Installing file 1 of ?');
  assert.equal(a.el('f-install').disabled, true);
});

test('size() picks KB, one-decimal MB and whole MB', () => {
  const a = app();
  assert.equal(a.run('size(0)'), '1 KB');
  assert.equal(a.run('size(1536)'), '2 KB');
  assert.equal(a.run('size(1048576)'), '1.0 MB');
  assert.equal(a.run('size(10485760)'), '10 MB');
});

test('Onshape folder defaults once, keeps a typed folder, and Choose updates it', async () => {
  const calls = [];
  const a = app(async (cmd, args) => {
    calls.push([cmd, args]);
    if (cmd === 'onshape_available') return true;
    if (cmd === 'default_folder') return '/home/me/Onshape';
    if (cmd === 'choose_folder') return calls.chosen;
    return {};
  });
  await a.run('onshapeOpen()');
  assert.equal(a.el('o-folder').value, '/home/me/Onshape');
  assert.equal(a.el('o-folder-full').textContent, '/home/me/Onshape');
  assert.deepEqual(plain(calls.find(c => c[0] === 'default_folder')[1]), { name: 'Onshape' });
  await a.run('onshapeOpen()');
  assert.equal(calls.filter(c => c[0] === 'default_folder').length, 1);
  calls.chosen = '/data/designs';
  await a.el('o-choose').click();
  assert.equal(a.el('o-folder').value, '/data/designs');
  assert.equal(a.el('o-into').textContent, 'Saves into designs');
  assert.deepEqual(plain(calls.filter(c => c[0] === 'choose_folder').pop()[1]), { start: '/home/me/Onshape' });
  calls.chosen = null;
  await a.el('o-choose').click();
  assert.equal(a.el('o-folder').value, '/data/designs');
});

test('Start is disabled when Onshape export is unavailable or already running', async () => {
  let available = false;
  const a = app(async cmd => cmd === 'onshape_available' ? available : cmd === 'default_folder' ? '/f' : {});
  await a.run('onshapeOpen()');
  assert.equal(a.el('o-unavailable').hidden, false);
  assert.equal(a.el('o-start').disabled, true);
  available = true;
  await a.run('onshapeOpen()');
  assert.equal(a.el('o-unavailable').hidden, true);
  assert.equal(a.el('o-start').disabled, false);
  a.run('beginRun(null)');
  await a.run('onshapeOpen()');
  assert.equal(a.el('o-start').disabled, true);
});

test('submit sends links split by line, the folder and the STEP choice', async () => {
  const requests = [];
  const a = app(async (cmd, args) => { if (cmd === 'onshape_start') requests.push(args); return {}; });
  a.el('o-all').checked = false; // For links, a first-time user unchecks this.
  a.el('o-all').change();
  a.el('o-links').value = 'https://a\r\nhttps://b\nhttps://c';
  a.el('o-folder').value = '/out';
  a.el('o-step').checked = true;
  a.el('o-drawings').checked = false;
  a.el('o-form').submit({ preventDefault() {} });
  await a.run('eventsReady');
  await new Promise(setImmediate);
  assert.deepEqual(plain(requests[0].links), ['https://a', 'https://b', 'https://c']);
  assert.equal(requests[0].outputDir, '/out');
  assert.equal(requests[0].step, true);
  assert.equal(requests[0].drawings, false);
  assert.equal(requests[0].slow, false);
});

test('All documents I own replaces the links, shows its note, and leaves link requests unchanged', async () => {
  const requests = [];
  const a = app(async (cmd, args) => { if (cmd === 'onshape_start') requests.push(plain(args)); return {}; });
  a.el('o-all').checked = false; // For links, a first-time user unchecks this.
  a.el('o-all').change();
  const submit = async () => {
    a.el('o-form').submit({ preventDefault() {} });
    await a.run('eventsReady');
    await new Promise(setImmediate);
    a.run("handleEvent({type:'ended', state:'done'})");
  };
  assert.match(html, /id="o-all" type="checkbox"[^>]*> All documents I own/);
  assert.match(html, /id="o-all-hint" class="hint" hidden>[^<]*uncheck this to paste links/);
  a.el('o-links').value = 'https://a';
  a.el('o-folder').value = '/out';
  await submit();
  assert.equal('allDocuments' in requests[0], false);
  a.el('o-all').checked = true;
  a.el('o-all').change();
  assert.equal(a.el('o-links-field').hidden, true);
  assert.equal(a.el('o-all-hint').hidden, false);
  await submit();
  assert.deepEqual(requests[1].links, []);
  assert.equal(requests[1].allDocuments, true);
  assert.equal('confirmed' in requests[1], false);
  a.el('o-again').click();
  assert.equal(a.el('o-all').checked, false);
  assert.equal(a.el('o-links-field').hidden, false);
  assert.equal(a.el('o-all-hint').hidden, true);
});

test('other workspaces are off at first, offered only with all documents, and sent only then', async () => {
  const requests = [];
  const a = app(async (cmd, args) => { if (cmd === 'onshape_start') requests.push(plain(args)); return {}; });
  const submit = async () => {
    a.el('o-form').submit({ preventDefault() {} });
    await a.run('eventsReady');
    await new Promise(setImmediate);
    a.run("handleEvent({type:'ended', state:'done'})");
  };
  assert.match(html, /<div id="o-workspaces-field" hidden>\s*<label class="check"><input id="o-workspaces" type="checkbox" aria-describedby="o-workspaces-hint"> Also save the other workspaces \(branches\)<\/label>/);
  assert.match(html, /id="o-workspaces-hint" class="hint">Saved after the default ones, and takes longer\./);
  assert.doesNotMatch(html, /id="o-workspaces"[^>]*checked/);
  assert.equal(a.el('o-workspaces').checked, false);
  a.el('o-folder').value = '/out';
  a.el('o-all').checked = true;
  a.el('o-all').change();
  assert.equal(a.el('o-workspaces-field').hidden, false);
  await submit();
  assert.equal('allWorkspaces' in requests[0], false);
  a.el('o-workspaces').checked = true;
  await submit();
  assert.equal(requests[1].allDocuments, true);
  assert.equal(requests[1].allWorkspaces, true);
  // Checked, and then links after all: the hidden box no longer counts.
  a.el('o-all').checked = false;
  a.el('o-all').change();
  assert.equal(a.el('o-workspaces-field').hidden, true);
  a.el('o-links').value = 'https://a';
  await submit();
  assert.equal('allWorkspaces' in requests[2], false);
  a.el('o-again').click();
  assert.equal(a.el('o-workspaces').checked, false);
  assert.equal(a.el('o-workspaces-field').hidden, true);
});

test('drawing formats and named versions are under More options, and show what goes on', async () => {
  const html = fs.readFileSync(__dirname + '/index.html', 'utf8');
  // One line each: the checkbox or the name, and its menu beside it.
  assert.match(html, /<div class="pair"><label class="check"><input id="o-step"[^>]*> <span id="o-step-name">Shapes as<\/span><\/label>\s*<select id="o-shape-formats"/);
  assert.match(html, /<div class="pair"><label class="check"><input id="o-drawings"[^>]*> <span id="o-drawings-name">Drawings as<\/span><\/label>\s*<select id="o-drawing-formats"/);
  assert.match(html, /<div class="pair"><label for="o-versions">Named versions<\/label>\s*<select id="o-versions"/);
  const unfinished = { links: [], outputDir: '/out', step: true, drawings: true, slow: false, waitForAllowance: true, allDocuments: true, drawingFormats: 'pdf,dxf', versions: 'all' };
  const a = app(async cmd => cmd === 'onshape_unfinished' ? unfinished : {});
  await a.run('eventsReady');
  await new Promise(setImmediate);
  assert.equal(a.el('o-drawing-formats').value, 'pdf,dxf');
  assert.equal(a.el('o-versions').value, 'all');
});

test('named versions are off at first and sent only when chosen', async () => {
  const requests = [];
  const a = app(async (cmd, args) => { if (cmd === 'onshape_start') requests.push(plain(args)); return {}; });
  const html = fs.readFileSync(__dirname + '/index.html', 'utf8');
  assert.match(html, /<select id="o-versions" aria-describedby="o-versions-hint">\s*<option value="" selected>None<\/option>/);
  assert.match(html, /id="o-versions-hint" class="hint">[^<]*<\/span><\/summary><p class="hint">[^<]*\(no feature histories\)/);
  const submit = async () => {
    a.el('o-form').submit({ preventDefault() {} });
    await new Promise(setImmediate);
    a.run("handleEvent({type:'ended', state:'done'})");
  };
  a.el('o-folder').value = '/out';
  a.el('o-links').value = 'https://a';
  await submit();
  assert.equal('versions' in requests[0], false);
  for (const value of ['3', 'all']) {
    a.el('o-versions').value = value;
    await submit();
    assert.equal(requests.at(-1).versions, value);
  }
  a.el('o-again').click();
  assert.equal(a.el('o-versions').value, '');
});

test('Resume, a reload, and the stored request keep the choice of versions', async () => {
  for (const versions of ['3', 'all', null]) {
    const history = {
      request: { documents: ['https://a'], output_dir: '/out', step: true, drawings: true, slow: false, wait_for_allowance: true, all_documents: false, versions },
      events: [{ sequence: 1, output_dir: '/out', event: { type: 'started' } }],
    };
    const calls = [];
    const a = app(async (cmd, args) => { calls.push([cmd, plain(args ?? {})]); return cmd === 'onshape_history' ? history : {}; }, undefined, history);
    await a.run('eventsReady');
    a.run("handleEvent({type:'ended', state:'canceled'})");
    a.el('o-resume').click();
    await new Promise(setImmediate);
    assert.equal(calls.find(c => c[0] === 'onshape_start')[1].versions, versions ?? undefined);
  }
  const a = app();
  const stored = versions => plain(a.run(`checkedRequest(${JSON.stringify({ links: ['https://a'], outputDir: '/out', step: true, drawings: true, slow: false, waitForAllowance: true, versions })})`));
  assert.equal(stored('3').versions, '3');
  assert.equal(stored('all').versions, 'all');
  assert.equal('versions' in stored(7), false);
});

test('Resume and a reload keep the choice of other workspaces', async () => {
  for (const all_workspaces of [true, false, undefined]) {
    const history = {
      request: { documents: [], output_dir: '/out', step: true, drawings: true, slow: false, wait_for_allowance: true, all_documents: true, all_workspaces },
      events: [{ sequence: 1, output_dir: '/out', event: { type: 'started' } }],
    };
    const calls = [];
    const a = app(async (cmd, args) => { calls.push([cmd, plain(args ?? {})]); return cmd === 'onshape_history' ? history : {}; }, undefined, history);
    await a.run('eventsReady');
    a.run("handleEvent({type:'ended', state:'canceled'})");
    a.el('o-resume').click();
    await new Promise(setImmediate);
    const start = calls.find(c => c[0] === 'onshape_start')[1];
    assert.equal(start.allDocuments, true);
    assert.equal(start.allWorkspaces, all_workspaces ? true : undefined);
  }
});

test('a reload restores the kind of request and the count, with nothing to agree to', async () => {
  const history = {
    request: { documents: [], output_dir: '/out', step: true, slow: false, wait_for_allowance: true, all_documents: true },
    events: [
      { sequence: 1, output_dir: '/out', event: { type: 'started' } },
      { sequence: 2, event: { type: 'listed', documents: 3, not_owned: 0, trashed: 0, folders: 0, folders_not_opened: 0 } },
    ],
  };
  const open = app(undefined, undefined, history);
  await open.run('eventsReady');
  assert.equal(open.run('lastRequest.allDocuments'), true);
  assert.match(open.el('o-step-text').textContent, /You own 3 documents/);
  assert.doesNotMatch(html, /id="[or]-confirm"/);
});

test('an empty account and a list cut off say so at the end', () => {
  const a = app();
  a.run("beginRun(null); handleEvent({type:'listed', documents:0, not_owned:4, trashed:0, folders:0})");
  a.run("handleEvent({type:'finished', saved:0, failed:0, skipped:0, renamed:0}); handleEvent({type:'ended', state:'done'})");
  assert.match(a.el('o-step-text').textContent, /This account owns no documents on cad\.onshape\.com\. Left out: 4 owned by another account\./);
  a.run("beginRun(null); handleEvent({type:'finished', saved:0, failed:0, skipped:0, renamed:0, halted:'list_incomplete'})");
  a.run("handleEvent({type:'ended', state:'failed', message:'x'})");
  assert.match(a.el('o-step-text').textContent, /could not be read to the end, so nothing was exported/);
});

test('folders that could not be opened are named once at the end, whatever the result', () => {
  const a = app();
  const end = (listed, state) => {
    a.run(`beginRun(null); handleEvent({type:'listed', not_owned:0, trashed:0, ${listed}})`);
    a.run("handleEvent({type:'finished', saved:1, failed:0, skipped:0, renamed:0})");
    a.run(`handleEvent({type:'ended', state:'${state}', message:''})`);
    return a.el('o-step-text').textContent;
  };
  for (const state of ['done', 'failed', 'canceled']) {
    const text = end('documents:4, folders:5, folders_not_opened:2', state);
    assert.equal(text.split('2 folders could not be opened, so documents in them may be missing.').length, 2, text);
  }
  const none = end('documents:0, folders:1, folders_not_opened:1', 'done');
  assert.match(none, /No documents were found on cad\.onshape\.com\./);
  assert.equal(none.split('1 folder could not be opened').length, 2, none);
  assert.doesNotMatch(end('documents:4, folders:5, folders_not_opened:0', 'done'), /folder[s]? could not/);
});

test('a link from the address bar saves the whole document unless only its tab is asked for', async () => {
  const sent = [];
  const a = app(async (cmd, args) => { if (cmd === 'onshape_start') sent.push(plain(args)); return {}; });
  a.el('o-all').checked = false;
  a.el('o-all').change();
  a.el('o-folder').value = '/out';
  assert.equal(a.el('o-one-tab-field').hidden, true);
  a.el('o-links').value = 'https://cad.onshape.com/documents/a/w/b/e/c';
  a.el('o-links').input();
  assert.equal(a.el('o-one-tab-field').hidden, false);
  assert.equal(a.run('formRequest(false)').wholeDocuments, true);
  assert.equal('wholeDocuments' in a.run('formRequest(true)'), false);
  await a.run('eventsReady');
  await a.run('startOnshape(formRequest(false))');
  assert.equal(sent[0].wholeDocuments, true);
  // Resume, Try again, and the export after a check bring all tabs too.
  assert.equal(a.run('lastRequest.wholeDocuments'), true);
  assert.equal(a.run("checkedRequest({ step: true, drawings: true, slow: false, waitForAllowance: true, links: ['x'], outputDir: '/out', wholeDocuments: true }).wholeDocuments"), true);
  await a.run('onshapeRunning = false; startOnshape(lastRequest)');
  assert.equal(sent[1].wholeDocuments, true);
  a.el('o-one-tab').checked = true;
  assert.equal('wholeDocuments' in a.run('formRequest(false)'), false);
  a.el('o-all').checked = true;
  a.el('o-all').change();
  assert.equal(a.el('o-one-tab-field').hidden, true);
});

test('links box preserves blank lines and spaces for backend line numbers', async () => {
  const requests = [];
  const a = app(async (cmd, args) => { if (cmd === 'onshape_start') requests.push(args); return {}; });
  a.el('o-all').checked = false; // For links, a first-time user unchecks this.
  a.el('o-all').change();
  a.el('o-links').value = ' \r\n  https://company.onshape.com/documents/a/w/b?view=1#tab  \n\nhttps://example.com/';
  a.el('o-folder').value = '/out';
  a.el('o-form').submit({ preventDefault() {} });
  await a.run('eventsReady');
  await new Promise(setImmediate);
  assert.deepEqual(plain(requests[0].links), [' ', '  https://company.onshape.com/documents/a/w/b?view=1#tab  ', '', 'https://example.com/']);
});

test('an unknown stored pace falls back to normal', () => {
  const a = app(undefined, undefined, undefined, new Map([['onshape-pace', 'turbo']]));
  assert.equal(a.el('o-pace').value, 'normal');
});

test('Start errors show as an error and a link edit clears them', async () => {
  const a = app(async cmd => { if (cmd === 'onshape_start') throw 'Plain string failure'; return {}; });
  await a.run("startOnshape({outputDir:'/x'})");
  assert.equal(a.el('o-message').textContent, 'Error: Plain string failure');
  assert.equal(a.el('o-message').attrs.role, 'alert');
  a.el('o-links').input();
  assert.equal(a.el('o-message').textContent, '');
});

test('a late Stop reply preserves the completed outcome', async () => {
  let reply;
  const a = app(cmd => cmd === 'onshape_stop' ? new Promise(resolve => { reply = resolve; }) : {});
  a.run('beginRun(null)');
  const stopping = a.el('o-stop').click();
  a.run("endRun('done', 'Complete')");
  reply(false);
  await stopping;
  assert.equal(a.el('o-step-text').textContent, 'Complete');
  assert.equal(a.run('onshapeRunning'), false);
});

test('Resume repeats the last request; Again returns to a clean form; Open uses the run folder', async () => {
  const calls = [];
  const a = app(async (cmd, args) => { calls.push([cmd, args]); return cmd === 'onshape_available' ? true : cmd === 'default_folder' ? '/d' : {}; });
  a.run("lastRequest = {links:['x'], outputDir:'/r'}; runFolder = '/r'");
  a.el('o-resume').click();
  await a.run('eventsReady');
  await new Promise(setImmediate);
  assert.deepEqual(plain(calls.find(c => c[0] === 'onshape_start')[1].links), ['x']);
  a.el('o-open').click();
  assert.deepEqual(plain(calls.find(c => c[0] === 'open_folder')[1]), { path: '/r' });
  a.el('o-links').value = 'old';
  a.run("endRun('failed','x')");
  a.el('o-again').click();
  assert.equal(a.el('o-links').value, '');
  assert.equal(a.el('o-form').hidden, false);
  assert.equal(a.el('o-run').hidden, true);
  assert.equal(a.active(), 'o-links');
});

test('Forget sign-in reports removal, nothing saved, and failure', async () => {
  for (const [result, expected] of [[true, 'Done. Onshape will ask you to sign in next time.'], [false, 'No saved sign-in to forget. Start an export to sign in to Onshape.'], [Error('Locked'), 'Error: Error: Locked']]) {
    const a = app(async cmd => { if (cmd === 'onshape_forget_sign_in') { if (result instanceof Error) throw result; return result; } return {}; });
    await a.el('o-forget').click();
    assert.equal(a.el('o-forget-msg').textContent, expected);
  }
});

test('sign-in needed text, history failure shows an error', async () => {
  const a = app();
  a.run("beginRun(null); handleEvent({type:'sign_in_needed'})");
  assert.match(a.el('o-step-text').textContent, /^Sign in to Onshape in the browser window/);
  const bad = app(async () => ({}), async () => () => {}, { get events() { throw Error('No history'); }, request: null });
  await bad.run('eventsReady');
  assert.equal(bad.el('o-message').textContent, 'Error: Error: No history');
});

test('Fusion result shows optional timing and zero stall counts', () => {
  const a = app();
  a.run(`renderFusionResult({seconds_per_step:{open:1,step:2,f3d:3,formats:4,close:5},stall_max_seconds:6,stalls_over_5s:0})`);
  assert.equal(a.el('f-result').textContent, 'Time per design: 15.0 s (opening 1.0 s, STEP 2.0 s, .f3d 3.0 s, other 5.0 s)\nFusion paused at most 6.0 s; 0 times over 5 s');
  a.run('renderFusionResult({counts:{exported:2}})');
  assert.equal(a.el('f-result').textContent, 'exported: 2');
  a.run('renderFusionResult(null)');
  assert.equal(a.el('f-result').hidden, true);
});


test('progress and errors expose explicit live announcements', () => {
  const a = app();
  a.run("setProgress($('o-run'), 2, 5, '2 of 5 Part Studios')");
  assert.equal(a.el('o-run.progress-text').attrs['aria-live'], 'polite');
  assert.equal(a.el('o-run.progress-text').attrs['aria-atomic'], 'true');
  a.run("message($('o-message'), 'Unavailable', true)");
  assert.equal(a.el('o-message').attrs['aria-live'], 'assertive');
  a.run("message($('o-message'), 'Ready')");
  assert.equal(a.el('o-message').attrs['aria-live'], 'polite');
});

test('controls have names and preserve native tab order', () => {
  for (const match of html.matchAll(/<button\b([^>]*)>([\s\S]*?)<\/button>/g)) {
    assert.ok(/aria-label="[^"]+"/.test(match[1]) || match[2].replace(/<[^>]*>/g, '').trim());
  }
  for (const id of ['o-links', 'o-pace', 'o-step', 'o-shape-formats', 'o-drawings', 'o-drawing-formats']) {
    assert.ok(new RegExp('<label[^>]*>[\\s\\S]*?id="' + id + '"[\\s\\S]*?<\\/label>').test(html), id);
  }
  assert.doesNotMatch(html, /tabindex="[1-9]/);
  assert.match(css, /prefers-reduced-motion: reduce/);
});

test('Fusion fallback never claims to know the newest release or offers a downgrade', async () => {
  for (const note of [
    'GitHub could not be reached, so CAD Lifeboat offers the copy built into it.',
    'Could not read the release from GitHub: GitHub rate limit reached. Using the built-in copy.',
  ]) {
    for (const [version, action] of [['0.6.1', 'up_to_date'], ['2.0.0', 'installed_is_newer']]) {
      const { a } = await openFusion(fusionStatus({
        installed: { version }, offer: { version: '0.6.1', source: 'built_in', note },
        plan: { action, installed: version },
      }));
      assert.equal(a.el('f-installed').textContent, 'Fusion Bulk Export ' + version);
      assert.equal(a.el('f-note').textContent, note);
      assert.equal(a.el('f-note').hidden, false);
      assert.equal(a.el('f-install').hidden, true);
      assert.doesNotMatch(a.el('f-message').textContent, /newest|latest/);
    }
  }
});

test('Fusion newer release explains the next install and uses that checked offer', async () => {
  const calls = [];
  const a = app(async cmd => {
    calls.push(cmd);
    if (cmd === 'fusion_status') return fusionStatus({
      installed: { version: '0.6.1' }, plan: { action: 'update' },
    });
    if (cmd === 'fusion_install') return { version: '1.2.0', restart_fusion: true };
    return { state: 'stopped' };
  });
  a.run("show('fusion')");
  await new Promise(setImmediate);
  assert.equal(a.el('f-installed').textContent, 'Fusion Bulk Export 0.6.1');
  assert.equal(a.el('f-message').textContent, 'Fusion Bulk Export 1.2.0 is available. Click Update to install it now.');
  assert.equal(calls.includes('fusion_install'), false);
  await a.el('f-install').click();
  assert.equal(calls.filter(cmd => cmd === 'fusion_install').length, 1);
  assert.equal(a.el('f-installed').textContent, 'Fusion Bulk Export 1.2.0');
  assert.match(a.el('f-step-open').innerHTML, /Quit Fusion/);
});

test('Fusion diagnostics allow only fixed fields and numeric values', () => {
  const a = app();
  const text = a.run(`fusionDiagnostics({version:'1.2.3',os:'macos'}, '0.6.1', {
    counts:{exported:2,failed:0,private_name:999},
    seconds_per_step:{open:1.5,step:2,f3d:3,formats:4,close:0.5,private_name:99},
    stall_max_seconds:6,stalls_over_5s:0,stopped_code:'memory'
  })`);
  assert.match(text, /app_version: 1.2.3/);
  assert.match(text, /addin_version: 0.6.1/);
  assert.match(text, /os: 1/);
  assert.match(text, /count_exported: 2/);
  assert.match(text, /seconds_per_design_close: 0.5/);
  assert.match(text, /longest_pause_seconds: 6/);
  assert.match(text, /pauses_over_5s: 0/);
  assert.match(text, /stop_code: 1/);
  assert.doesNotMatch(text, /private_name|999/);
  for (const line of text.split('\n')) assert.match(line, /^[a-z0-9_]+: -?[0-9]+(?:\.[0-9]+)*$/);
});

test('Fusion diagnostics reject planted names in every input field', () => {
  const a = app();
  const clean = {version:'1.2.3',os:'windows',addinVersion:'0.6.1',result:{
    counts:{hubs:1,projects:1,files:1,designs:1,unreadable:0,exported:1,
      up_to_date:0,files_up_to_date:0,skipped:0,unsupported:0,failed:0},
    seconds_per_step:{open:1,step:1,f3d:1,formats:1,close:1},
    stall_max_seconds:1,stalls_over_5s:0,stopped_code:'memory',
    hub:'',project:'',design:'',user:'',path:'',errors:[{message:''}]
  }};
  function plant(value) {
    if (value && typeof value === 'object') return Object.fromEntries(Object.entries(value).map(([k,v]) => [k,plant(v)]));
    return 'PLANTED_PRIVATE_NAME';
  }
  a.context.poisoned = plant(clean);
  const text = a.run('fusionDiagnostics(poisoned, poisoned.addinVersion, poisoned.result)');
  assert.doesNotMatch(text, /PLANTED_PRIVATE_NAME/);
  assert.doesNotMatch(a.run(`fusionDiagnostics({version:'1.2.3-PLANTED_PRIVATE_NAME',os:'PLANTED_PRIVATE_NAME'}, 'PLANTED_PRIVATE_NAME', null)`), /PLANTED_PRIVATE_NAME/);
  a.context.bad = {counts:{exported:Infinity,failed:NaN},seconds_per_step:{open:-1}};
  assert.doesNotMatch(a.run('fusionDiagnostics({}, null, bad)'), /Infinity|NaN/);
});

test('Copy diagnostics writes plain text and handles clipboard failure', async () => {
  const a = app(async () => ({version:'1.2.3',os:'windows'}));
  a.run("fusionAddinVersion = '0.6.1'; renderFusionResult({counts:{exported:3}})");
  await a.el('f-copy-diagnostics').click();
  assert.match(a.el('clipboard').textContent, /count_exported: 3/);
  assert.equal(a.el('f-copy-message').textContent, 'Troubleshooting details copied.');
  a.run("navigator.clipboard.writeText = async () => { throw Error('/private/name'); }");
  await a.el('f-copy-diagnostics').click();
  assert.equal(a.el('f-copy-diagnostics').disabled, false);
  assert.equal(a.el('f-copy-message').textContent, 'Error: Could not copy troubleshooting details. Try again.');
});

test('Fusion running progress shows counts and quiet time at the five minute boundary', () => {
  const a = app();
  const job = { done: 3, total: 7, failed: 0, updated: '2026-12-01T00:00:00Z' };
  a.context.job = job;
  a.run("renderFusionJob(job, Date.parse(job.updated) + 299000)");
  assert.equal(a.el('f-job').hidden, false);
  assert.match(a.el('f-job').textContent, /3 of 7 items done; 0 failed/);
  assert.match(a.el('f-job').textContent, /Last update 4 min ago/);
  assert.doesNotMatch(a.el('f-job').textContent, /large design/);
  a.run("renderFusionJob(job, Date.parse(job.updated) + 300000)");
  assert.match(a.el('f-job').textContent, /Fusion may be busy with one large design/);
  a.run('renderFusionJob({done:0,total:null,failed:2,updated:"invalid"})');
  assert.match(a.el('f-job').textContent, /0 of \? items done; 2 failed/);
  assert.match(a.el('f-job').textContent, /time unavailable/);
  a.run("renderFusionJob(job, Date.parse(job.updated) + 86400001)");
  assert.equal(a.el('f-job').hidden, true);
  a.run('renderFusionJob(null)');
  assert.equal(a.el('f-job').hidden, true);
  assert.equal(a.el('f-job').textContent, '');
});

test('Fusion polling refreshes running progress and clears it on completion', async () => {
  let progress = { done: 1, total: 2, failed: 1, updated: new Date().toISOString() };
  const a = app(async cmd => cmd === 'fusion_job_progress' ? progress : {});
  await a.run('pollFusion()');
  assert.match(a.el('f-job').textContent, /1 of 2 items done; 1 failed/);
  progress = null;
  await a.run('pollFusion()');
  assert.equal(a.el('f-job').hidden, true);
});

test('Fusion live steps use fixed labels and elapsed time and clear between designs', () => {
  const a = app();
  const now = Date.now();
  const job = { updated: new Date(now).toISOString(), done: 1, total: 2 };
  for (const [step, label] of [['references', 'Reading links'], ['link_tree', 'Reading linked designs'],
    ['open', 'Opening'], ['inspect', 'Inspecting the design'], ['f3d', 'Writing the .f3d'],
    ['step', 'Writing the STEP'], ['formats', 'Writing other formats'], ['close', 'Closing'],
    ['thumbnail', 'Saving the thumbnail']]) {
    a.run(`renderFusionJob(${JSON.stringify({...job, step: {step, started: now / 1000 - 65, name: 'private'}})}, ${now})`);
    assert.ok(a.el('f-job').textContent.includes(label + ', 1 min 5 s.'));
    assert.ok(!a.el('f-job').textContent.includes('private'));
  }
  for (const step of [null, {}, {step:'unknown', started:now / 1000},
    {step:'open', started:now / 1000 - 86401}, {step:'open', started:'bad'},
    {step:'open', started:now / 1000 + 1}]) {
    a.run(`renderFusionJob(${JSON.stringify({...job, step})}, ${now})`);
    assert.ok(!a.el('f-job').textContent.includes('min 5 s'));
    assert.equal(a.el('f-job').textContent.split('\n').length, 2);
  }
  for (const [left, text] of [[1, 'about 1 minute.'], [20, 'about 20 minutes.'], [125, 'about 2 h 05 min.']]) {
    a.run(`renderFusionJob(${JSON.stringify({...job, step: {step: 'open', started: now / 1000, minutes_left: left}})}, ${now})`);
    assert.ok(a.el('f-job').textContent.includes('Time left: ' + text));
  }
  a.run('renderFusionJob(null)');
  assert.equal(a.el('f-job').hidden, true);
});

test('Fusion terminal outcomes render guidance and unknown codes have a next step', () => {
  const a = app();
  for (const code of a.run('Object.keys(fusionGuidance)')) {
    a.run(`renderFusionResult({state:${JSON.stringify(code)}})`);
    assert.equal(a.el('f-result').hidden, false);
    assert.equal(a.el('f-result').textContent, a.run(`fusionGuidance[${JSON.stringify(code)}].join('\\n')`));
  }
  a.run("renderFusionResult({state:'failed',stopped_code:'disk_full'})");
  assert.match(a.el('f-result').textContent, /disk is full/);
  a.run("renderFusionResult({reason:'future_code'})");
  assert.equal(a.el('f-result').textContent, a.run("fusionGuidance.error.join('\\n')"));
});

test('long result names wrap, and the tooltip holds the full path', () => {
  const a = app();
  const rows = [];
  a.el('o-saved').prepend = row => rows.push(row);
  const path = '/exports/' + 'document<&>'.repeat(1000) + '.step';
  a.context.longPath = path;
  a.run("handleEvent({type:'saved',path:longPath}); handleEvent({type:'no_step',part_studio:longPath})");
  assert.equal(rows[0].textContent, path.slice('/exports/'.length));
  assert.equal(rows[0].title, path);
  assert.ok(rows[1].textContent.startsWith(path));
  // Plain list items: hundreds of them must not become hundreds of Tab stops.
  for (const row of rows) assert.notEqual(row.tabIndex, 0);
  assert.match(css, /\.saved li \{[^}]*overflow-wrap: anywhere/);
});

test('500 saved files come back in order after a reload', () => {
  const a = app();
  const rows = [];
  a.el('o-saved').appendChild = row => rows.push(row);
  a.context.savedPaths = Array.from({length: 500}, (_, i) => '/exports/' + i + 'x'.repeat(2000) + '.step');
  a.run("receiveEvent({job:'job',event:{type:'job_status',status:{state:'running',saved:savedPaths}}})");
  assert.equal(rows.length, 500);
  assert.equal(rows[0].title, a.context.savedPaths[499]);
  assert.equal(rows[499].title, a.context.savedPaths[0]);
});

test('long folder paths and errors preserve their complete text', () => {
  const a = app();
  const text = 'long-unbroken-value'.repeat(1000);
  a.el('o-folder').value = text;
  a.run('updateFolderText()');
  assert.equal(a.el('o-folder-full').textContent, text);
  a.context.longError = text;
  a.run("handleEvent({type:'error',plain:longError})");
  assert.equal(a.el('o-step-text').textContent, 'Error: ' + text);
  assert.match(css, /\.row > \*, \.progress-text, \.actions > \*, select \{ min-width: 0; max-width: 100%;/);
});

test('Fusion output actions use backend availability and never page paths', async () => {
  const calls = [];
  const a = app(async (cmd, args) => { if (cmd === 'fusion_open_output') calls.push([cmd, args]); return {}; });
  a.run('renderFusionResult(null)');
  assert.equal(a.el('f-open-report').hidden, true);
  assert.equal(a.el('f-open-folder').hidden, true);
  a.run('renderFusionResult({state: "done", folder_available: true, report_available: false})');
  assert.equal(a.el('f-open-report').hidden, true);
  assert.equal(a.el('f-open-folder').hidden, false);
  a.run('renderFusionResult({state: "done", folder_available: true, report_available: true})');
  assert.equal(a.el('f-open-report').hidden, false);
  a.el('f-result').textContent = '/somewhere else';
  await a.el('f-open-report').click();
  await a.el('f-open-folder').click();
  assert.deepEqual(plain(calls), [['fusion_open_output', {report: true}], ['fusion_open_output', {report: false}]]);
});

test('Fusion state table shows the right buttons, at most one primary, and focus on a visible control', async t => {
  const back = 'fusion[data-back]';
  const copy = 'f-copy-diagnostics';
  const install = 'f-install';
  const report = 'f-open-report';
  const folder = 'f-open-folder';
  const ready = { installed: { version: '1.2.0' }, plan: { action: 'up_to_date' } };
  // The buttons of the start panel, shown once an add-in is in Fusion.
  const own = ['f-choose', 'f-start'];
  const start = 'f-start';
  const rows = [
    { name: 'Fusion missing on this platform', status: { supported: false }, buttons: [back], primary: null },
    { name: 'add-in missing', status: {}, buttons: [back, copy, install], primary: install },
    { name: 'outdated', status: { installed: { version: '1.0.0' }, plan: { action: 'update' } }, buttons: [back, ...own, copy, install], primary: install },
    { name: 'newer', status: { installed: { version: '2.0.0' }, plan: { action: 'installed_is_newer', installed: '2.0.0' } }, buttons: [back, ...own, copy], primary: start },
    { name: 'running export', status: { ...ready, agent: { state: 'running', busy: 'job' } }, job: { updated: new Date().toISOString(), done: 1, total: 2 }, buttons: [back, 'fv-copy'], primary: null },
    { name: 'not started', status: { ...ready, agent: { state: 'not_running' } }, setup: true, buttons: [back, ...own, copy], primary: start },
    ...['button', 'job'].map(busy => ({ name: 'busy with ' + busy, status: { ...ready, agent: { state: 'running', busy } }, live: /Wait for the export to finish/, setup: false, buttons: [back, 'fv-copy'], primary: null })),
    { name: 'finished with failures', status: ready, result: { state: 'done', counts: { failed: 2 }, report_available: true, folder_available: true }, guidance: /finished with failures.*Export again to retry/s, buttons: [back, ...own, copy, report, folder], primary: report },
    { name: 'stopped for memory', status: ready, result: { state: 'failed', stopped_code: 'memory', report_available: true }, guidance: /Restart Fusion/, buttons: [back, ...own, copy, report], primary: report },
    { name: 'stopped', status: ready, result: { state: 'stopped', report_available: true, folder_available: true }, buttons: [back, ...own, copy, report, folder], primary: report },
    { name: 'done with report', status: ready, result: { state: 'done', report_available: true, folder_available: true }, buttons: [back, ...own, copy, report, folder], primary: report },
    { name: 'done without report', status: ready, result: { state: 'done', folder_available: true }, buttons: [back, ...own, copy, folder], primary: folder },
    { name: 'job file damaged', status: ready, damaged: true, buttons: [back, ...own, copy], primary: start },
  ];
  for (const row of rows) await t.test(row.name, async () => {
    let status = fusionStatus(row.status);
    const a = app(async cmd => {
      if (cmd === 'fusion_status') return status;
      if (cmd === 'fusion_job_progress') {
        if (row.damaged) throw Error('Invalid job data');
        return row.job || null;
      }
      if (cmd === 'fusion_result') return row.result || null;
      return {};
    });
    // Read initial button attributes from the page; model hidden ancestors as well.
    const ids = [back];
    const section = html.split('<section id="fusion"')[1].split('</section>')[0];
    for (const match of section.matchAll(/<button\b([^>]*)>/g)) {
      const attrs = match[1];
      const id = attrs.match(/id="([^"]+)"/)?.[1];
      if (!id) continue;
      ids.push(id);
      a.el(id).hidden = /\bhidden\b/.test(attrs);
      a.el(id).disabled = /\bdisabled\b/.test(attrs);
      if (/class="primary"/.test(attrs)) a.el(id).classList.add('primary');
      const panel = id.startsWith('fv-') ? 'f-view' : 'fusion-main';
      const inExport = ['f-choose', 'f-start'].includes(id);
      a.el(id).closest = () => a.el('fusion').hidden || a.el(panel).hidden || inExport && a.el('f-export').hidden ? {} : null;
    }
    a.el('f-view').hidden = true;
    const visible = id => !a.el(id).hidden && !a.el(id).closest?.('[hidden]');
    const assertFocus = () => assert.ok(visible(a.active()), 'focused control must be visible');
    a.run("show('fusion')");
    assertFocus();
    await new Promise(setImmediate);
    assert.deepEqual(ids.filter(visible), row.buttons);
    assert.deepEqual(ids.filter(id => visible(id) && a.el(id).classList.contains('primary')), row.primary ? [row.primary] : []);
    assertFocus();
    if (row.setup !== undefined) assert.equal(a.el('f-setup').hidden, !row.setup);
    if (row.live) assert.match(a.el('f-live').querySelector('.live-text').textContent, row.live);
    if (row.guidance) {
      assert.match(a.el('f-result').textContent, row.guidance);
      assert.equal(a.el('f-steps').hidden, true);
      assert.doesNotMatch(a.el('f-message').textContent, /steps below/);
    }
    // Polling can remove a previously focused output action.
    if (row.result) {
      a.el(row.primary).focus();
      a.run('renderFusionResult(null)');
      assertFocus();
    }
    // Rechecking can hide a previously focused install action.
    if (row.primary === install) {
      a.el(install).focus();
      status = fusionStatus(ready);
      await a.run('fusionOpen()');
      assertFocus();
    }
  });
});

test('Fusion damaged manifest offers repair through update and an unwritable folder explains retry', async () => {
  const calls = [];
  const a = app(async cmd => {
    calls.push(cmd);
    if (cmd === 'fusion_status') return fusionStatus({
      installed: { version: null }, plan: { action: 'update', from: null },
      offer: { source: 'built_in', version: '1.2.0' },
    });
    if (cmd === 'fusion_install') throw 'Could not write the add-in. Check free disk space and that the add-ins folder is writable, then try again.';
    return {};
  });
  await a.run('fusionOpen()');
  assert.equal(a.el('f-installed').textContent, 'Fusion Bulk Export (version unknown)');
  assert.equal(a.el('f-offer').textContent, '1.2.0 (built into CAD Lifeboat)');
  assert.equal(a.el('f-install').textContent, 'Update to 1.2.0');
  assert.equal(a.el('f-install').disabled, false);
  await a.el('f-install').click();
  assert.ok(calls.includes('fusion_install'));
  assert.match(a.el('f-message').textContent, /folder is writable, then try again/);
  assert.equal(a.el('f-installed').textContent, 'Fusion Bulk Export (version unknown)');
  assert.equal(a.el('f-install').disabled, false);
});


test('Onshape state table shows the right buttons, at most one primary, visible focus, and failure guidance', async t => {
  const back = 'onshape[data-back]';
  const form = [back, 'o-start', 'o-choose', 'o-pick', 'o-check', 'o-forget'];
  const running = [back, 'o-stop', 'o-check', 'o-forget'];
  const stopped = [back, 'o-resume', 'o-open', 'o-again', 'o-check', 'o-forget'];
  const rows = [
    { name: 'empty', buttons: form, primary: 'o-start' },
    { name: 'invalid links', error: 'Line 1 is not an Onshape document link. Open the document in Onshape and copy the address bar.', buttons: form, primary: 'o-start', next: /Open the document in Onshape and copy the address bar\./ },
    { name: 'sign-in needed', event: { type: 'sign_in_needed' }, buttons: running, next: /Sign in to Onshape in the browser window CAD Lifeboat opened\./ },
    { name: 'running', event: { type: 'progress', n: 1, total: 2 }, buttons: running },
    { name: 'paused', event: { type: 'paused', until: '2026-12-16T12:00:00Z' }, buttons: running, next: /CAD Lifeboat carries on by itself\./ },
    { name: 'stopped', event: { type: 'ended', state: 'canceled' }, buttons: stopped, primary: 'o-resume' },
    { name: 'finished', event: { type: 'ended', state: 'done' }, buttons: [back, 'o-open', 'o-again', 'o-check', 'o-forget'] },
    { name: 'finished with failures', event: { type: 'ended', state: 'failed', message: 'Saved 1 Part Studio; 1 could not be saved. Run it again to retry them. See lifeboat-onshape.log for details.' }, buttons: stopped, primary: 'o-resume', next: /Run it again to retry them\./ },
    { name: 'disk full', event: { type: 'ended', state: 'failed', message: 'The output disk is full. The export stopped; finished files are kept. Free some space or choose another folder, then run the export again.' }, buttons: stopped, primary: 'o-resume', next: /Free some space or choose another folder, then run the export again\./ },
    { name: 'browser missing', event: { type: 'ended', state: 'failed', message: 'Install Google Chrome, Microsoft Edge, or Chromium, then open this app again.' }, buttons: stopped, primary: 'o-resume', next: /Install Google Chrome, Microsoft Edge, or Chromium, then open this app again\./ },
  ];
  for (const row of rows) await t.test(row.name, async () => {
    const a = app(async cmd => {
      if (cmd === 'onshape_available') return true;
      if (cmd === 'default_folder') return '/exports';
      if (cmd === 'onshape_start' && row.error) throw Error(row.error);
      return {};
    });
    const ids = [back];
    const section = html.split('<section id="onshape"')[1].split('</section>')[0];
    // Model initial HTML attributes and hidden ancestors, as in the Fusion table.
    for (const match of section.matchAll(/<(?:button|input|textarea|select|form|div)\b([^>]*)>/g)) {
      const attrs = match[1];
      const id = attrs.match(/id="([^"]+)"/)?.[1];
      if (!id) continue;
      a.el(id).hidden = /\bhidden\b/.test(attrs);
      a.el(id).disabled = /\bdisabled\b/.test(attrs);
      if (/class="primary"/.test(attrs)) a.el(id).classList.add('primary');
      if (match[0].startsWith('<button')) ids.push(id);
      const parent = ['o-choose', 'o-pick', 'o-start', 'o-folder', 'o-links', 'o-pace', 'o-step', 'o-drawings', 'o-versions', 'o-all', 'o-workspaces', 'o-linked', 'o-company', 'o-address', 'o-message'].includes(id) ? 'o-form'
        : ['o-stop', 'o-resume', 'o-open', 'o-again', 'o-step-text', 'o-paused'].includes(id) ? 'o-run' : id.startsWith('o-docs-') ? 'o-docs' : id.startsWith('r-') ? 'o-view' : null;
      a.el(id).closest = () => a.el('onshape').hidden || (parent && a.el(parent).hidden) ? {} : null;
    }
    const visible = id => !!id && !a.el(id).hidden && !a.el(id).closest?.('[hidden]');
    const assertFocus = () => {
      assert.ok(visible(a.active()), 'focused control must be visible');
      assert.ok(ids.includes(a.active()) || ['onshapeh1, h2', 'o-result-title', 'o-links', 'o-folder', 'o-pace', 'o-step', 'o-drawings'].includes(a.active()), 'focus must be on the heading or a control');
      assert.equal(a.el(a.active()).disabled, false);
    };
    await a.run('eventsReady');
    a.run("show('onshape')");
    await new Promise(setImmediate);
    assertFocus();
    if (row.event || row.error) {
      await a.run("startOnshape({links:['invalid'], outputDir:'/exports'})");
      assertFocus();
      if (row.event) a.run('handleEvent(' + JSON.stringify(row.event) + ')');
    }
    assert.deepEqual(ids.filter(visible), row.buttons);
    const primary = ids.filter(id => visible(id) && a.el(id).classList.contains('primary'));
    assert.ok(primary.length <= 1);
    assert.deepEqual(primary, row.primary ? [row.primary] : []);
    assert.equal(a.el(back).classList.contains('primary'), false);
    assert.ok(primary.every(id => !/copy|back/i.test(id)));
    assertFocus();
    if (row.next) {
      const feedback = ['o-message', 'o-step-text', 'o-paused'].filter(visible).map(id => a.el(id).textContent).join('\n');
      assert.match(feedback, row.next, 'show a plain next step');
    }
  });
});

test('Fusion file payloads render safely across missing and unexpected types', () => {
  const cases = [null, false, 42, 'private payload', [], {},
    {state:'future_state', reason:{toString:'private payload'}, counts:{'Private payload':99, exported:{secret:1}},
      seconds_per_step:{open:'private payload', close:-1}, stalls_over_5s:[], stall_max_seconds:{}},
    {done:{secret:1}, total:['private payload'], failed:false, updated:{}, step:{started:[], step:{}}},
    {state:'running', done:2, total:5, failed:0, counts:{exported:2}, future:true}];
  for (const payload of cases) {
    const a = app();
    a.context.payload = payload;
    for (const renderer of ['renderAgent', 'renderFusionJob', 'renderFusionResult']) {
      assert.doesNotThrow(() => a.run(`${renderer}(payload)`));
    }
    for (const id of ['f-result', 'f-job', 'f-live.live-text']) {
      assert.doesNotMatch(a.el(id).textContent, /private|secret|\[object Object\]|NaN|Infinity/);
    }
  }
});

test('Fusion result shows every step and count the add-in writes', () => {
  const a = app();
  a.run("renderFusionResult({counts:{exported:2, files_up_to_date:3, linked_copies:1}, seconds_per_step:{open:1, step:1, f3d:1, references:2, link_tree:3, record:1}})");
  const text = a.el('f-result').textContent;
  assert.match(text, /exported: 2; files up to date: 3; linked copies: 1/);
  assert.match(text, /Time per design: 9\.0 s .*other 6\.0 s/);
});

test('Fusion replaces previous file state when the next read is missing', () => {
  const a = app();
  a.run("renderAgent({state:'running'}); renderFusionJob({done:1}); renderFusionResult({state:'done',counts:{exported:1}})");
  a.run('renderAgent(null); renderFusionJob(null); renderFusionResult(null)');
  assert.equal(a.el('f-job').hidden, true);
  assert.equal(a.el('f-result').hidden, true);
  assert.match(a.el('f-live.live-text').textContent, /Waiting/);
});

for (const cmd of [
  'set_zoom', 'app_info', 'fusion_status', 'fusion_job_progress', 'fusion_result',
  'fusion_install', 'fusion_agent', 'fusion_open_output', 'onshape_available',
  'default_folder', 'choose_folder', 'save_folder_problem', 'onshape_start', 'onshape_history',
  'onshape_stop', 'onshape_pace', 'onshape_pause', 'onshape_show_browser', 'onshape_unfinished', 'onshape_forget_unfinished', 'open_folder', 'onshape_forget_sign_in', 'onshape_sign_in_again', 'onshape_check_stop', 'backup_on', 'backup_off', 'backup_now',
  'fusion_backup_on', 'fusion_backup_off', 'fusion_backup_answer', 'fusion_backup_by_itself',
]) {
  test(cmd + ' remains visible with guidance when invoke never answers', async () => {
    const a = app(() => new Promise(() => {}));
    await new Promise(setImmediate);
    a.context.window.__TAURI__.core.invoke = () => new Promise(() => {});
    a.run(`invoke('${cmd}')`);
    await new Promise(setImmediate);
    const label = a.run(`commandLabels['${cmd}']`);
    assert.ok(label);
    // A quick command never shows; after 2 s it does.
    assert.equal(a.el('command-waits').hidden, true);
    // Startup commands that never answer have their own timers too.
    const timers = [...a.timers.values()];
    assert.ok(timers.every(timer => timer.ms === 2000 || timer.ms === 60000));
    timers.filter(timer => timer.ms === 2000).forEach(timer => timer.fn());
    assert.equal(a.el('command-waits').hidden, false);
    assert.ok(a.el('command-waits').textContent.includes(label + '…'));
    timers.filter(timer => timer.ms === 60000).forEach(timer => timer.fn());
    assert.match(a.el('command-waits').textContent, /Still waiting after 60 seconds/);
    assert.match(a.el('command-waits').textContent, /restart CAD Lifeboat/);
    assert.ok(a.run(`commandWaits.has('${cmd}')`));
  });
}

test('settled commands clear their guidance and timers without clearing other waits', async () => {
  const a = app(async () => ({}));
  await new Promise(setImmediate);
  let resolve, reject;
  a.context.window.__TAURI__.core.invoke = cmd => new Promise((yes, no) => {
    if (cmd === 'choose_folder') resolve = yes;
    else reject = no;
  });
  const first = a.run("invoke('choose_folder')");
  const second = a.run("invoke('fusion_install').catch(() => {})");
  for (const timer of a.timers.values()) timer.fn();
  resolve('/output');
  assert.equal(await first, '/output');
  assert.doesNotMatch(a.el('command-waits').textContent, /folder selection/);
  assert.match(a.el('command-waits').textContent, /Installing/);
  reject(Error('failed'));
  await second;
  assert.equal(a.el('command-waits').hidden, true);
  assert.equal(a.timers.size, 0);
});

// Exercise the exact browser scripts against a server rather than a simulated reader.
for (const binary of [true, false]) {
  test('Onshape catches a stalled body (' + (binary ? 'binary' : 'text') + ')', async t => {
    await downloadServerTest(t, binary, true);
  });
  test('Onshape keeps a slowly moving body (' + (binary ? 'binary' : 'text') + ')', async t => {
    await downloadServerTest(t, binary, false);
  });
}
async function downloadServerTest(t, binary, stall) {
  const http = require('node:http');
  const source = fs.readFileSync(__dirname + '/../crates/onshape-export/src/browser.rs', 'utf8');
  const script = name => source.match(new RegExp('const ' + name + ': &str = r#"([\\s\\S]*?)"#;'))[1];
  // Production has no timeout option. Only this test substitutes a shorter limit.
  const fetchScript = script('FETCH_JS').replace('const stallMs = 120000;', 'const stallMs = 1500;');
  const readScript = script('READ_DOWNLOAD_JS');
  const timers = new Set();
  const server = http.createServer((req, res) => {
    res.writeHead(200, { 'Content-Type': binary ? 'application/octet-stream' : 'text/plain' });
    res.write('a');
    if (!stall) {
      let sent = 1;
      const timer = setInterval(() => {
        res.write('a');
        if (++sent === 4) {
          clearInterval(timer);
          res.end();
        }
      }, 1000);
      timers.add(timer);
    }
  });
  if (!await listenLocally(t, server)) return;
  const origin = 'http://127.0.0.1:' + server.address().port;
  const context = vm.createContext({
    location: { origin }, URL, fetch, AbortController, setTimeout, clearTimeout,
    performance, btoa, document: { cookie: '' },
  });
  try {
    const response = await vm.runInContext('(' + fetchScript + ')', context)({
      method: 'GET', path: origin + '/', body: null, binary, request_id: 'test',
    });
    assert.equal(response.stream, 'test');
    const read = vm.runInContext('(' + readScript + ')', context);
    let data = '';
    const consume = async () => {
      for (;;) {
        const chunk = await read('test');
        data += Buffer.from(chunk.base64, 'base64').toString();
        if (chunk.done) return;
      }
    };
    if (stall) {
      await assert.rejects(consume(), /Onshape stopped sending data for 2 minutes.*Check your connection and retry this item/);
      assert.equal(data, 'a');
    } else {
      await consume();
      assert.equal(data, 'aaaa');
    }
    assert.equal(vm.runInContext('globalThis.__lifeboatDownloads.size', context), 0);
  } finally {
    for (const timer of timers) clearInterval(timer);
    server.closeAllConnections();
    await new Promise(resolve => server.close(resolve));
  }
}


test('Fusion call line follows the optional agent field for every call kind', async () => {
  let agent = {state: 'running', version: '0.6.1', busy: 'job'};
  const a = app(async cmd => cmd === 'fusion_agent' ? agent : {});
  await a.run('pollFusion()');
  assert.equal(a.el('f-call').hidden, true);
  const doing = {open: 'opening a design', export: 'exporting a design', close: 'closing a design',
    listing: 'listing folders', references: 'reading links between designs'};
  for (const kind of Object.keys(doing)) {
    agent.fusion_call = {kind, seconds: 961};
    await a.run('pollFusion()');
    assert.equal(a.el('f-call').hidden, false);
    assert.equal(a.el('f-call').textContent,
      'Fusion has been ' + doing[kind] + ' for 16 minutes. Large designs can take this long.');
  }
  delete agent.fusion_call;
  await a.run('pollFusion()');
  assert.equal(a.el('f-call').hidden, true);
  assert.equal(a.el('f-call').textContent, '');
  for (const fusion_call of [null, {}, {kind:'unknown',seconds:900},
    {kind:'open',seconds:-1}, {kind:'open',seconds:Infinity}, {kind:'open',seconds:'900'}]) {
    a.context.agent = {...agent, fusion_call};
    a.run('renderAgent(agent)');
    assert.equal(a.el('f-call').hidden, true);
  }
  a.run("renderAgent({state:'running',fusion_call:{kind:'export',seconds:900}}); renderAgent(null)");
  assert.equal(a.el('f-call').hidden, true);
});

// Native Tab navigation follows source order; no custom Tab handler is needed.
test('every screen has a heading focus target and buttons in reading order', () => {
  const expected = {
    home: ['go-fusion', 'go-onshape', 'newer-open', 'go-check', 'about-source', 'about-license', 'about-privacy', 'about-credits', 'about-report'],
    fusion: ['back', 'f-choose', 'f-start', 'f-copy-diagnostics', 'f-open-report', 'f-open-folder', 'f-install', 'fv-report', 'fv-folder', 'fv-back', 'fv-stop', 'fv-copy'],
    onshape: ['back', 'o-start', 'o-choose', 'o-pick', 'o-docs-check', 'o-docs-uncheck', 'o-docs-export', 'o-docs-cancel', 'r-browser', 'r-pause', 'r-again', 'r-stop', 'r-open', 'r-overview', 'r-more', 'r-show-all', 'r-show-failed', 'r-follow', 'o-stop', 'o-resume', 'o-open', 'o-again', 'o-check', 'o-forget'],
    check: ['back', 'c-choose', 'c-stop', 'c-again', 'c-pages'],
  };
  const screens = [...html.matchAll(/<section id="([^"]+)" class="screen"[^>]*>([\s\S]*?)<\/section>/g)];
  assert.deepEqual(screens.map(m => m[1]), Object.keys(expected));
  for (const [, id, content] of screens) {
    assert.match(content, /<h[12] tabindex="-1">/);
    const buttons = [...content.matchAll(/<button\b([^>]*)>/g)];
    assert.deepEqual(buttons.map(m => m[1].match(/id="([^"]+)"/)?.[1] || 'back'), expected[id]);
    for (const [, attrs] of buttons) {
      assert.doesNotMatch(attrs, /tabindex|aria-hidden/);
      assert.match(attrs, /type="(?:button|submit)"/);
    }
    const a = app();
    a.run(`show('${id}')`);
    // Home returns focus to the button that opened the last screen.
    assert.equal(a.active(), id === 'home' ? 'go-fusion' : id + 'h1, h2');
    for (const shiftKey of [false, true]) {
      let prevented = false;
      a.handlers.keydown[0]({key:'Tab', shiftKey, preventDefault() { prevented = true; }});
      assert.equal(prevented, false);
    }
  }
  assert.doesNotMatch(html, /<dialog|role="dialog"/);
});

test('identical errors do not mutate the live text again, including failed completion', () => {
  const a = app();
  let text = '', writes = 0;
  Object.defineProperty(a.el('o-step-text'), 'textContent', {
    get: () => text, set: value => { text = value; writes++; },
  });
  a.run("handleEvent({type:'error',plain:'Unavailable'}); handleEvent({type:'error',plain:'Unavailable'}); endRun('failed', 'Unavailable')");
  assert.equal(text, 'Error: Unavailable');
  assert.equal(writes, 1);
  a.run("message($('o-step-text'), ''); message($('o-step-text'), 'Unavailable', true)");
  assert.equal(writes, 3);
});

test('Fusion status text has live regions without nested announcements', () => {
  assert.match(html, /id="f-result"[^>]*role="status"/);
  assert.match(html, /class="row" role="status"/);
  assert.doesNotMatch(html, /class="panel status"[^>]*role="status"/);
});

for (const state of ['done', 'failed', 'canceled']) {
  test('a disappearing Stop button keeps focus after ' + state, () => {
    const a = app();
    a.run("show('onshape'); lastRequest = {outputDir:'/exports'}; beginRun(null)");
    assert.equal(a.active(), 'o-stop');
    a.run(`endRun('${state}', 'Finished')`);
    assert.equal(a.el('o-stop').hidden, true);
    assert.equal(a.el(a.active()).hidden, false);
    assert.equal(a.active(), 'o-result-title');
  });
}

test('Onshape final summaries use exporter counts once and replace transient progress', async t => {
  const rows = [
    ['empty', 0, 0, 0, 'done'],
    ['one', 1, 0, 0, 'done'],
    ['500', 500, 0, 0, 'done'],
    ['already saved', 0, 0, 500, 'done'],
    ['mixed', 2, 1, 3, 'failed', 'Saved 2 tabs; 1 could not be saved. Run it again to retry them.'],
    ['allowance', 2, 0, 1, 'failed', "Onshape's request allowance is used up. Run it again tomorrow."],
    ['refusals', 2, 3, 1, 'failed', 'Saved 2 tabs. Access was refused.'],
    ['disk', 2, 1, 1, 'failed', 'Saved 2 tabs. Free disk space before trying again.'],
    ['stop', 2, 0, 1, 'canceled'],
    ['early error', 0, 1, 0, 'failed', 'Browser could not start.'],
  ];
  for (const [name, saved, failed, skipped, state, message] of rows) await t.test(name, () => {
    const a = app();
    a.run('beginRun(null)');
    a.run(`handleEvent({type:'progress',n:0,total:${saved + failed + skipped}})`);
    a.run("handleEvent({type:'error',plain:'Temporary error'}); handleEvent({type:'paused',until:'" + ISO + "'})");
    const before = a.el('o-step-text').textContent;
    a.run('handleEvent(' + JSON.stringify({type:'finished', saved, failed, skipped}) + ')');
    assert.equal(a.el('o-step-text').textContent, before, 'finished does not publish a second summary');
    a.run('handleEvent(' + JSON.stringify({type:'ended', state, message}) + ')');
    const text = a.el('o-step-text').textContent;
    assert.equal((text.match(/\d+ saved, \d+ failed, \d+ already saved\./g) || []).length, 1);
    assert.ok(text.includes(`${saved} saved, ${failed} failed, ${skipped} already saved.`));
    assert.match(text, /Open the folder|Export more|Run it again|trying again|Choose Resume/);
    assert.doesNotMatch(text, /Temporary error|Saving|Saved \d+ tabs/);
    assert.equal(a.el('o-paused').hidden, true);
    assert.equal(a.el('o-step-text').classList.contains('error'), state === 'failed');
    assert.equal(a.run('onshapeRunning'), false);
    a.run('beginRun(null)');
    assert.equal(a.run('onshapeSummary'), null);
  });
});

test('empty tabs are counted apart, and not as failures', async () => {
  for (const [empty_tabs, text] of [[1, ' 1 empty tab, nothing to save.'], [12, ' 12 empty tabs, nothing to save.']]) {
    const a = app();
    a.run('handleEvent(' + JSON.stringify({ type: 'finished', saved: 3, failed: 0, skipped: 0, empty_tabs }) + ')');
    a.run("handleEvent({type:'ended', state:'done'})");
    assert.ok(a.el('o-step-text').textContent.includes('3 saved, 0 failed, 0 already saved.' + text));
  }
});

test('tabs whose configurations all looked like the default one are said at the end', () => {
  for (const [same_shape_tabs, text] of [[1, 'Configurations of 1 tab were not saved'], [3, 'Configurations of 3 tabs were not saved']]) {
    const a = app();
    a.run('handleEvent(' + JSON.stringify({ type: 'finished', saved: 3, failed: 0, skipped: 0, same_shape_tabs }) + ')');
    a.run("handleEvent({type:'ended', state:'done'})");
    assert.ok(a.el('o-step-text').textContent.includes(text));
  }
});

test('documents that designs use and the backup lacks are a note at the end, not a failure', () => {
  for (const [linked_documents, text] of [
    [{ designs: 3, documents: 2, other_revision: 0 }, ' 3 designs use parts from 2 documents that aren’t in this backup.'],
    [{ designs: 1, documents: 1, other_revision: 0 }, ' 1 design uses parts from 1 document that isn’t in this backup.'],
    [{ designs: 2, documents: 0, other_revision: 1 }, ' 2 designs use parts from 1 document that this backup has only in part or at another revision.'],
    [{ designs: 4, documents: 1, other_revision: 2 }, ' 4 designs use parts from 1 document that isn’t in this backup, and from 2 that it has only in part or at another revision.'],
  ]) {
    const a = app();
    a.run('handleEvent(' + JSON.stringify({ type: 'finished', saved: 3, failed: 0, skipped: 0, linked_documents }) + ')');
    a.run("handleEvent({type:'ended', state:'done'})");
    assert.ok(a.el('o-step-text').textContent.includes('3 saved, 0 failed, 0 already saved.' + text));
    assert.equal(a.el('o-step-text').classList.contains('error'), false);
  }
  const a = app();
  a.run("handleEvent({type:'finished', saved:3, failed:0, skipped:0}); handleEvent({type:'ended', state:'done'})");
  assert.equal(a.el('o-step-text').textContent.includes('designs'), false);
});

test('configurations that are not saved are said at the end, with their number', () => {
  for (const [configurations, text] of [
    [{ tabs: 17, in_all: 81, saved: 0, not_known: 35 }, '17 tabs have more configurations in Onshape (81 in all), and only the default one of each is saved. For 35 others, such as assemblies, this is not known.'],
    [{ tabs: 1, in_all: 8, saved: 0, not_known: 1 }, '1 tab has more configurations in Onshape (8 in all), and only the default one is saved. For 1 other tab, this is not known.'],
    [{ tabs: 3, in_all: 1280, saved: 49, not_known: 0 }, '3 tabs have more configurations in Onshape than are saved (1,280 in all, 49 saved beside the default one of each).'],
    [{ tabs: 1, in_all: 0, saved: 0, not_known: 0 }, '1 tab has more configurations in Onshape than are saved.'],
    [{ tabs: 0, in_all: 0, saved: 0, not_known: 3 }, 'Whether 3 tabs, such as assemblies, have more configurations than the saved one is not known.'],
  ]) {
    const a = app();
    a.run('handleEvent(' + JSON.stringify({ type: 'finished', saved: 3, failed: 0, skipped: 0, configurations }) + ')');
    assert.ok(a.run("runWords({ state: 'finished', saved: 1, skipped: 0, failed: 0, document: { total: 1 } })")[1].endsWith(' ' + text));
    a.run("handleEvent({type:'ended', state:'done'})");
    assert.ok(a.el('o-step-text').textContent.includes('3 saved, 0 failed, 0 already saved. ' + text));
  }
  const a = app();
  a.run("handleEvent({type:'finished', saved:3, failed:0, skipped:0}); handleEvent({type:'ended', state:'done'})");
  assert.doesNotMatch(a.el('o-step-text').textContent, /configurations/);
});

test('other documents and configurations that are not saved are both said at the end', () => {
  const a = app();
  const linked_documents = { designs: 1, documents: 1, other_revision: 0 };
  const configurations = { tabs: 1, in_all: 8, saved: 0, not_known: 0 };
  const both = ' 1 design uses parts from 1 document that isn’t in this backup. 1 tab has more configurations in Onshape (8 in all), and only the default one is saved.';
  a.run('handleEvent(' + JSON.stringify({ type: 'finished', saved: 3, failed: 0, skipped: 0, linked_documents, configurations }) + ')');
  assert.ok(a.run("runWords({ state: 'finished', saved: 1, skipped: 0, failed: 0, document: { total: 1 } })")[1].endsWith(both));
  a.run("handleEvent({type:'ended', state:'done'})");
  assert.ok(a.el('o-step-text').textContent.includes('3 saved, 0 failed, 0 already saved.' + both));
});

test('one end message has the counts, the tabs left out, and the folders not opened', () => {
  const a = app();
  a.run("beginRun(null); handleEvent({type:'listed', documents:2, not_owned:0, trashed:0, folders:3, folders_not_opened:1})");
  a.run("handleEvent({type:'finished', saved:3, failed:0, skipped:0, renamed:0, not_saved:{drawing:1, feature_studio:2}}); handleEvent({type:'ended', state:'done'})");
  assert.equal(a.el('o-step-text').textContent, '3 saved, 0 failed, 0 already saved. Not saved: 1 drawing tab and 2 feature studio tabs. Open the folder to see your files or choose Export more. 1 folder could not be opened, so documents in it may be missing. Export those documents with their links.');
});

test('drawing formats beside PDF are sent, and restored, only when chosen', async () => {
  const requests = [];
  const a = app(async (cmd, args) => { if (cmd === 'onshape_start') requests.push(plain(args)); return {}; });
  a.el('o-folder').value = '/out';
  a.el('o-links').value = 'https://a';
  a.el('o-step').checked = true;
  a.el('o-wait').checked = true;
  a.el('o-drawings').checked = true;
  a.el('o-drawing-formats').value = 'pdf,dwg,dxf';
  a.el('o-form').submit({ preventDefault() {} });
  await a.run('eventsReady');
  await new Promise(setImmediate);
  assert.equal(requests[0].drawingFormats, 'pdf,dwg,dxf');
  assert.equal(a.run(`checkedRequest(${JSON.stringify(requests[0])}).drawingFormats`), 'pdf,dwg,dxf');

  for (const [drawings, value] of [[true, 'pdf'], [false, 'pdf,dwg']]) {
    const other = [];
    const b = app(async (cmd, args) => { if (cmd === 'onshape_start') other.push(plain(args)); return {}; });
    b.el('o-folder').value = '/out';
    b.el('o-links').value = 'https://a';
    b.el('o-drawings').checked = drawings;
    b.el('o-drawing-formats').value = value;
    b.el('o-form').submit({ preventDefault() {} });
    await b.run('eventsReady');
    await new Promise(setImmediate);
    assert.equal('drawingFormats' in other[0], false);
  }

  const restored = app(undefined, undefined, {
    request: { documents: ['https://a'], output_dir: '/out', step: true, drawings: true, drawing_dwg: false, drawing_dxf: true, slow: false, wait_for_allowance: true },
    events: [{ sequence: 1, output_dir: '/out', event: { type: 'started' } }],
  });
  await restored.run('eventsReady');
  assert.equal(restored.run('lastRequest.drawingFormats'), 'pdf,dxf');
});

test('every configuration is sent only when chosen, with STEP files, and kept for a resume', async () => {
  for (const [step, chosen, sent] of [[true, false, false], [true, true, true], [false, true, false]]) {
    const requests = [];
    const a = app(async (cmd, args) => { if (cmd === 'onshape_start') requests.push(plain(args)); return {}; });
    a.el('o-folder').value = '/out';
    a.el('o-links').value = 'https://a';
    a.el('o-step').checked = step;
    a.el('o-drawings').checked = true;
    a.el('o-wait').checked = true;
    a.el('o-configurations').checked = chosen;
    a.el('o-form').submit({ preventDefault() {} });
    await a.run('eventsReady');
    await new Promise(setImmediate);
    assert.equal(requests[0].configurations === true, sent);
    assert.equal(a.run(`checkedRequest(${JSON.stringify(requests[0])}).configurations === true`), sent);
  }
});

test('Parasolid beside STEP is sent, and restored, only when chosen', async () => {
  for (const [step, value, sent] of [[true, 'step,parasolid', 'step,parasolid'], [true, 'step', undefined], [false, 'step,parasolid', undefined]]) {
    const requests = [];
    const a = app(async (cmd, args) => { if (cmd === 'onshape_start') requests.push(plain(args)); return {}; });
    a.el('o-folder').value = '/out';
    a.el('o-links').value = 'https://a';
    a.el('o-wait').checked = true;
    a.el('o-drawings').checked = true;
    a.el('o-step').checked = step;
    a.el('o-shape-formats').value = value;
    a.el('o-form').submit({ preventDefault() {} });
    await a.run('eventsReady');
    await new Promise(setImmediate);
    assert.equal(requests[0].shapeFormats, sent);
    assert.equal(a.run(`checkedRequest(${JSON.stringify(requests[0])}).shapeFormats`), sent);
  }

  const restored = app(undefined, undefined, {
    request: { documents: ['https://a'], output_dir: '/out', step: true, drawings: true, shape_parasolid: true, slow: false, wait_for_allowance: true },
    events: [{ sequence: 1, output_dir: '/out', event: { type: 'started' } }],
  });
  await restored.run('eventsReady');
  assert.equal(restored.run('lastRequest.shapeFormats'), 'step,parasolid');

  const unfinished = { links: [], outputDir: '/out', step: true, drawings: true, slow: false, waitForAllowance: true, allDocuments: true, shapeFormats: 'step,parasolid' };
  const b = app(async cmd => cmd === 'onshape_unfinished' ? unfinished : {});
  await b.run('eventsReady');
  await new Promise(setImmediate);
  assert.equal(b.el('o-shape-formats').value, 'step,parasolid');
});

test('all documents and drawings are sent together and restored together', async () => {
  const requests = [];
  const a = app(async (cmd, args) => { if (cmd === 'onshape_start') requests.push(plain(args)); return {}; });
  a.el('o-all').checked = true;
  a.el('o-drawings').checked = true;
  a.el('o-folder').value = '/out';
  a.el('o-form').submit({ preventDefault() {} });
  await a.run('eventsReady');
  await new Promise(setImmediate);
  assert.equal(requests[0].allDocuments, true);
  assert.equal(requests[0].drawings, true);
  const history = {
    request: { documents: [], output_dir: '/out', step: true, drawings: false, slow: false, wait_for_allowance: true, all_documents: true },
    events: [{ sequence: 1, output_dir: '/out', event: { type: 'started' } }],
  };
  const restored = app(undefined, undefined, history);
  await restored.run('eventsReady');
  assert.equal(restored.run('lastRequest.allDocuments'), true);
  assert.equal(restored.run('lastRequest.drawings'), false);
});

test('tabs of types that are not saved are counted in the end message', () => {
  for (const [not_saved, expected] of [
    [{ drawing: 1 }, ' Not saved: 1 drawing tab.'],
    [{ drawing: 2, feature_studio: 1 }, ' Not saved: 2 drawing tabs and 1 feature studio tab.'],
    [{ assembly: 1, drawing: 2, variable_studio: 3 }, ' Not saved: 1 assembly tab, 2 drawing tabs, and 3 variable studio tabs.'],
    [undefined, ''],
  ]) {
    const a = app();
    a.run('beginRun(null)');
    a.run('handleEvent(' + JSON.stringify({ type: 'finished', saved: 0, failed: 0, skipped: 0, not_saved }) + ')');
    a.run("handleEvent({type:'ended',state:'done'})");
    assert.equal(a.el('o-step-text').textContent, '0 saved, 0 failed, 0 already saved.' + expected + ' Open the folder to see your files or choose Export more.');
  }
});

test('the end says how many of a document’s tabs are saved, and names the others', () => {
  const words = not_saved => {
    const a = app();
    a.run('beginRun(null)');
    a.run('handleEvent(' + JSON.stringify({ type: 'finished', saved: 48, failed: 0, skipped: 2, not_saved }) + ')');
    return a.run("runWords({state:'finished',document:{total:1},documents:[],saved:1,skipped:0,failed:0})").join(' ');
  };
  assert.match(words({ billofmaterials: 1, publication: 1 }), /In it: 50 of 52 tabs\. Not saved: 1 billofmaterials tab and 1 publication tab\./);
  assert.match(words({}), /In it: 50 tabs\.$/);
});

test('a halt code in the finished event gives one plain sentence', async t => {
  const cases = {
    limit: /0 saved, 0 failed, 0 already saved\. Onshape's request allowance is used up; continue later\.$/,
    disk_full: /disk is full/,
    browser_closed: /browser window was closed\. Run it again/,
    network: /could not be reached/,
    unknown_code: /stopped early/,
  };
  for (const [halted, expected] of Object.entries(cases)) await t.test(halted, () => {
    const a = app();
    a.run('beginRun(null)');
    a.run('handleEvent(' + JSON.stringify({ type: 'finished', saved: 0, failed: 0, skipped: 0, halted }) + ')');
    a.run('handleEvent(' + JSON.stringify({ type: 'ended', state: 'failed', message: 'Saved 0 Part Studios. PRIVATE detail.' }) + ')');
    const text = a.el('o-step-text').textContent;
    assert.match(text, expected);
    assert.doesNotMatch(text, /PRIVATE/);
  });
});

test('a halt with code other keeps the reason that came with it', () => {
  const reason = 'The output folder is no longer available. Reconnect the disk or network folder, then run the export again.';
  const a = app();
  a.run('beginRun(null)');
  a.run('handleEvent(' + JSON.stringify({ type: 'finished', saved: 300, failed: 1, skipped: 0, halted: 'other' }) + ')');
  a.run('handleEvent(' + JSON.stringify({ type: 'ended', state: 'failed', message: 'Saved 300 tabs. ' + reason }) + ')');
  assert.equal(a.el('o-step-text').textContent, 'Error: 300 saved, 1 failed, 0 already saved. ' + reason);
  a.run('beginRun(null)');
  a.run('handleEvent(' + JSON.stringify({ type: 'finished', saved: 0, failed: 0, skipped: 0, halted: 'other' }) + ')');
  a.run("handleEvent({type:'ended', state:'failed'})");
  assert.match(a.el('o-step-text').textContent, /stopped early/);
});

test('the line about a wait shows the local date and time, for a job too', () => {
  const text = '3 of 9 saved. Carries on at ' + ISO + '.';
  const shown = '3 of 9 saved. Carries on at ' + local + '.';
  const a = app();
  a.run('beginRun(null); handleEvent(' + JSON.stringify({ type: 'step', text }) + ')');
  assert.equal(a.el('o-step-text').textContent, shown);
  const b = app();
  b.run('receiveEvent(' + JSON.stringify({ job: 'j', event: { type: 'job_status', status: { state: 'running', message: text } } }) + ')');
  assert.equal(b.el('o-step-text').textContent, shown);
});

test('the wait hint says how to carry on after closing the app', () => {
  assert.match(html, /id="o-wait-hint" class="hint">[^<]*<\/span><\/summary><p class="hint">[^<]*even if you close the browser window, or close the app and open it again later/);
  assert.doesNotMatch(html, /same links/);
});

 test('damaged and future pace settings reset visibly without rewriting storage', () => {
  for (const value of ['', '{', 'future', 'null']) {
    const storage = new Map([['onshape-pace', value]]);
    const a = app(undefined, undefined, undefined, storage);
    assert.equal(a.el('o-pace').value, 'normal');
    assert.match(a.el('o-message').textContent, /reset to Normal/);
    assert.equal(storage.get('onshape-pace'), value);
  }
});
test('unreadable preference starts normally and reports only once', () => {
  const storage = { get() { throw Error('permission denied'); }, set() { throw Error('permission denied'); } };
  const a = app(undefined, undefined, undefined, storage);
  assert.equal(a.el('o-pace').value, 'normal');
  const notice = a.el('o-message').textContent;
  assert.match(notice, /could not be read/);
  a.el('o-pace').value = 'slow';
  a.el('o-pace').change();
  assert.equal(a.el('o-message').textContent, notice);
  assert.equal(a.el('o-pace').value, 'slow');
});


test('Onshape halts keep their reason and single next step; a normal export clears them', async t => {
  const rows = [
    ["Onshape's request allowance for this account is nearly used up, so the export stopped and left the rest for your own work in Onshape. Saved 2 Part Studios; run it again tomorrow and it carries on where it stopped. See lifeboat-onshape.log for details.", "Onshape's request allowance for this account is nearly used up, so the export stopped and left the rest for your own work in Onshape. run it again tomorrow and it carries on where it stopped. See lifeboat-onshape.log for details."],
    ...[
      'Onshape refused the last 5 requests the same way, so the export stopped here: Onshape answered 400. What was saved is kept; run it again later to carry on from here.',
      'The output disk is full. The export stopped; finished files are kept. Free some space or choose another folder, then run the export again.',
      'The output folder is no longer available. The export stopped; finished files are kept. Reconnect the disk or network folder, then run the export again.',
    ].map(reason => ['Saved 2 tabs. ' + reason + ' See lifeboat-onshape.log for details.', reason + ' See lifeboat-onshape.log for details.']),
  ];
  for (const [message, guidance] of rows) await t.test(guidance, () => {
    for (const ownRequest of [false, true]) {
      const a = app();
      a.run(`lastRequest = ${ownRequest ? "{outputDir:'/exports'}" : 'null'}; beginRun(null)`);
      a.run("handleEvent({type:'error',plain:'Earlier failure'}); handleEvent({type:'finished',saved:2,failed:5,skipped:1})");
      a.run('handleEvent(' + JSON.stringify({type:'ended',state:'failed',message}) + ')');
      assert.equal(a.el('o-step-text').textContent, 'Error: 2 saved, 5 failed, 1 already saved. ' + guidance);
      assert.equal(a.el('o-resume').hidden, !ownRequest);
      assert.equal(a.el('o-resume').disabled, false);
      a.run('beginRun(null)');
      assert.equal(a.el('o-step-text').textContent, 'Opening Onshape in the browser…');
      assert.equal(a.el('o-step-text').classList.contains('error'), false);
      assert.equal(a.el('o-resume').hidden, true);
      a.run("handleEvent({type:'finished',saved:3,failed:0,skipped:2}); handleEvent({type:'ended',state:'done'})");
      assert.equal(a.el('o-step-text').textContent, '3 saved, 0 failed, 2 already saved. Open the folder to see your files or choose Export more.');
      assert.equal(a.el('o-step-text').classList.contains('error'), false);
      assert.equal(a.el('o-resume').hidden, true);
    }
  });
});

test('Fusion busy polling clears a previous result and its output buttons', () => {
  const a = app();
  a.run("renderFusionResult({state:'done',report_available:true,folder_available:true}); renderAgent({state:'running',busy:'button'})");
  assert.equal(a.el('f-result').textContent, '');
  assert.equal(a.el('f-open-report').hidden, true);
  assert.equal(a.el('f-open-folder').hidden, true);
  a.run("renderFusionResult({state:'done',report_available:true})");
  assert.equal(a.el('f-open-report').hidden, true);
});

test('relaunch without an unfinished export keeps pace and starts with a fresh form', async () => {
  const storage = new Map();
  const first = app(undefined, undefined, undefined, storage);
  first.el('o-pace').value = 'slow';
  first.el('o-pace').change();
  first.el('o-folder').value = '/previous-exports';
  first.el('o-links').value = 'previous document';
  first.run("lastRequest = {outputDir:'/previous-exports'}");

  const next = app(async cmd => cmd === 'default_folder' ? '/home/user/Documents/Lifeboat/Onshape' : true,
    undefined, undefined, storage);
  await next.run('onshapeOpen()');
  assert.equal(next.el('o-pace').value, 'slow');
  assert.equal(next.el('o-folder').value, '/home/user/Documents/Lifeboat/Onshape');
  assert.equal(next.el('o-links').value, '');
  assert.equal(next.run('lastRequest'), null);
  assert.match(html, /id="o-step"[^>]*checked/);
  assert.match(html, /id="o-drawings"[^>]*checked/);
});

test('result headings receive focus once and never on a hidden screen', () => {
  const a = app();
  a.run("show('fusion'); renderFusionResult({state:'done'})");
  assert.equal(a.active(), 'f-result-title');
  a.el('f-copy-diagnostics').focus();
  a.run("renderFusionResult({state:'done'})");
  assert.equal(a.active(), 'f-copy-diagnostics');
  a.run("renderFusionResult(null)");
  a.run("renderFusionResult({state:'done'}); renderFusionResult(null)");
  assert.equal(a.active(), 'fusionh1, h2');
  a.run("show('home'); renderFusionResult({state:'done'})");
  assert.equal(a.active(), 'go-fusion');
  a.run("show('onshape'); beginRun(null)");
  a.el('o-forget').focus();
  a.run("endRun('done')");
  assert.equal(a.active(), 'o-result-title');
  a.run("beginRun(null)");
  assert.equal(a.el('o-result-title').hidden, true);
  assert.equal(a.active(), 'o-stop');
  for (const id of ['o-result-title', 'f-result-title']) {
    assert.match(html, new RegExp('<h3 id="' + id + '" tabindex="-1" hidden>'));
  }
});

for (const point of ['before request', 'translation', 'download', 'progress save', 'twice']) {
  test(`Onshape cancellation at ${point} shows Cancelled and Resume`, () => {
    const a = app();
    a.run("lastRequest = {documents:['document'], outputDir:'/exports'}; beginRun(null)");
    if (point === 'progress save') a.run("handleEvent({type:'saved',path:'/exports/part.step'})");
    a.run("handleEvent({type:'ended',state:'canceled'})");
    if (point === 'twice') a.run("handleEvent({type:'ended',state:'canceled'})");
    assert.match(a.el('o-step-text').textContent, /^Cancelled\./);
    assert.equal(a.el('o-resume').hidden, false);
    assert.equal(a.el('o-stop').hidden, true);
    assert.equal(a.run('onshapeRunning'), false);
  });
}

function allowance(a, fields = {}) {
  a.run('handleEvent(' + JSON.stringify({ type: 'allowance', day: new Date().toISOString().slice(0, 10), remaining: 20, low: true, dropping_fast: false, ...fields }) + ')');
}

test('daily allowance warns once and progress preserves the warning', () => {
  const a = app();
  allowance(a);
  const warning = a.el('o-allowance');
  assert.equal(warning.hidden, false);
  assert.match(warning.textContent, /running low/);
  warning.textContent = 'already announced';
  allowance(a);
  a.run("handleEvent({type:'step',text:'Exporting'})");
  assert.equal(warning.textContent, 'already announced');
});

test('a small number that is full again within a minute says nothing', () => {
  const a = app();
  for (const remaining of [10, 1, 0, 800]) {
    allowance(a, { remaining, low: false, dropping_fast: remaining === 800 });
    assert.equal(a.el('o-allowance').hidden, true);
    assert.equal(a.el('o-allowance').textContent, '');
  }
});

test('zero that stays says try tomorrow, and the line goes when there is enough again', () => {
  const a = app();
  allowance(a, { remaining: 0 });
  assert.match(a.el('o-allowance').textContent, /Try tomorrow/);
  assert.equal(a.el('o-allowance').hidden, false);
  allowance(a, { remaining: 9, low: false });
  assert.equal(a.el('o-allowance').hidden, true);
  allowance(a);
  assert.match(a.el('o-allowance').textContent, /running low/);
});

test('zero allowance does not say try tomorrow when the run waits by itself', () => {
  const a = app();
  a.run('lastRequest = {waitForAllowance: true}');
  allowance(a, { remaining: 0 });
  assert.match(a.el('o-allowance').textContent, /used up\. CAD Lifeboat waits and carries on by itself\./);
  assert.doesNotMatch(a.el('o-allowance').textContent, /Try tomorrow/);
});

test('allowance clears on a new day and stale history cannot restore it', () => {
  const a = app();
  allowance(a);
  a.run("allowanceDay = '2000-01-01'; clearOldAllowance()");
  assert.equal(a.el('o-allowance').hidden, true);
  a.run("handleEvent({type:'allowance',day:'2000-01-01',remaining:0})");
  assert.equal(a.el('o-allowance').hidden, true);
  allowance(a);
  assert.equal(a.el('o-allowance').hidden, false);
});

test('no allowance header leaves the allowance line empty', () => {
  const a = app();
  a.run("handleEvent({type:'request',count:1}); handleEvent({type:'step',text:'Exporting'})");
  assert.equal(a.el('o-allowance').textContent, '');
  assert.match(html, /id="o-allowance"[^>]*hidden/);
});

// Inject listen outcomes so permission handling is covered even on unrestricted hosts.
for (const synchronous of [false, true]) {
  for (const code of ['EPERM', 'EACCES', 'EADDRINUSE', 'EIO']) {
    test(`local socket helper handles ${code} (${synchronous ? 'throw' : 'event'})`, async () => {
      const { EventEmitter } = require('node:events');
      const server = new EventEmitter();
      const error = Object.assign(new Error('listen failed'), { code });
      server.listen = (port, host) => {
        assert.equal(port, 0);
        assert.equal(host, '127.0.0.1');
        if (synchronous) throw error;
        queueMicrotask(() => server.emit('error', error));
      };
      const skips = [];
      const result = listenLocally({ skip: reason => skips.push(reason) }, server);
      if (code === 'EPERM' || code === 'EACCES') {
        assert.equal(await result, false);
        assert.deepEqual(skips, ['skipped: no local sockets']);
      } else {
        await assert.rejects(result, actual => actual === error);
        assert.deepEqual(skips, []);
      }
      assert.equal(server.listenerCount('error'), 0);
    });
  }
}
test('local socket helper allows a successful listener', async () => {
  const { EventEmitter } = require('node:events');
  const server = new EventEmitter();
  server.listen = (port, host, ready) => queueMicrotask(ready);
  assert.equal(await listenLocally({ skip() { assert.fail('unexpected skip'); } }, server), true);
  assert.equal(server.listenerCount('error'), 0);
});


test('Onshape summaries include renamed counts only when nonzero', () => {
  for (const state of ['done', 'failed', 'canceled']) {
    for (const renamed of [undefined, 0, 1, 500]) {
      const a = app();
      a.run('beginRun(null)');
      a.run('handleEvent(' + JSON.stringify({
        type: 'finished', saved: 2, failed: 1, skipped: 3, renamed,
      }) + ')');
      a.run('handleEvent(' + JSON.stringify({type: 'ended', state}) + ')');
      const text = a.el('o-step-text').textContent;
      const counts = '2 saved, 1 failed, 3 already saved' +
        (renamed ? ', ' + renamed + ' renamed' : '') + '.';
      assert.ok(text.includes(counts), text);
      assert.equal((text.match(/renamed/g) || []).length, renamed ? 1 : 0);
      assert.equal(a.el('o-step-text').classList.contains('error'), state === 'failed');
    }
  }
});

test('carry on is on by default and remembers the checkbox', () => {
  const storage = new Map();
  const a = app(undefined, undefined, undefined, storage);
  assert.equal(a.el('o-wait').checked, true);
  a.el('o-wait').checked = false;
  a.el('o-wait').change();
  const b = app(undefined, undefined, undefined, storage);
  assert.equal(b.el('o-wait').checked, false);
});

test('the export speed can be changed during an export and is kept for Resume', async () => {
  const calls = [];
  const storage = new Map();
  const a = app(async (cmd, args) => { calls.push([cmd, args]); return cmd === 'onshape_pace' ? true : {}; }, undefined, undefined, storage);
  await new Promise(setImmediate);
  a.run("startOnshape({links: ['x'], outputDir: '/tmp/x', step: true, slow: false, waitForAllowance: true})");
  await new Promise(setImmediate);
  assert.equal(a.el('o-live').hidden, false);
  assert.equal(a.el('o-run-speed').hidden, false);
  assert.equal(a.el('o-run-pace').value, 'normal');
  a.el('o-run-pace').value = 'slow';
  await a.el('o-run-pace').change();
  assert.deepEqual(JSON.parse(JSON.stringify(calls.filter(([cmd]) => cmd === 'onshape_pace'))), [['onshape_pace', { slow: true }]]);
  assert.equal(a.run('lastRequest.slow'), true);
  assert.equal(a.el('o-pace').value, 'slow');
  assert.equal(storage.get('onshape-pace'), 'slow');
  assert.match(a.el('o-run-pace-message').textContent, /next request/);
  a.run("endRun('canceled')");
  assert.equal(a.el('o-live').hidden, true);
});

test('a speed that could not be changed goes back and says so', async () => {
  const a = app(async cmd => { if (cmd === 'onshape_pace') throw Error('Unavailable'); return {}; });
  a.run("beginRun(null)");
  a.el('o-run-pace').value = 'slow';
  await a.el('o-run-pace').change();
  assert.equal(a.el('o-run-pace').value, 'normal');
  assert.match(a.el('o-run-pace-message').textContent, /could not be changed/);
});

test('a job from another program shows no speed, and going back is explained', () => {
  const a = app();
  a.run("beginRun({requester: 'x'})");
  assert.equal(a.el('o-run-speed').hidden, true);
  assert.equal(a.el('o-live').hidden, false);
  assert.match(html, /Going back doesn’t stop the export/);
});

// ---- the page of a running export (run.js) ----
const VIEW = {
  type: 'overview', state: 'running', step: 'save', document: { n: 14, total: 312, name: 'Vise' }, part: { n: 3, total: 5, name: 'Jaw' },
  saved: 11, skipped: 2, failed: 0, eta_after: 25, eta_after_break: false, waits: 0,
  documents: [{ name: 'Lamp', state: 'saved' }, { name: 'Clip', state: 'failed', reason: 'It has an error in Onshape.' }, { name: 'Vise', state: 'now' }],
};
async function running(invoke = async () => true, view = {}) {
  const calls = [];
  const a = app(async (cmd, args) => { calls.push([cmd, args]); return invoke(cmd, args); });
  await a.run('eventsReady');
  await new Promise(setImmediate);
  a.run("show('onshape')");
  await a.run("startOnshape({links: ['x'], outputDir: '/exports', step: true, slow: false, waitForAllowance: true})");
  // The page draws the same work at most once a second; here that second is over at once.
  const send = event => { a.context.sent = event; a.run('handleEvent(sent); if (runLate) showRun();'); };
  send({ ...VIEW, ...view });
  // A name on one line stands in two parts.
  return { a, calls, send, text: id => a.run(`cutShown.get('${id}')`) ?? a.el(id).textContent, shown: id => !a.el(id).hidden };
}
const planOf = a => a.el('r-plan').children.map(row => row.children.map(part => part.textContent).join('|'));

test('a running export says where it is, how much is left, and what comes next', async () => {
  const { a, text, shown } = await running();
  assert.ok(shown('o-view') && !shown('o-run') && !shown('o-form'));
  assert.equal(text('r-headline'), 'Saving your documents');
  assert.equal(text('r-document-n'), 'Document 14 of 312');
  assert.equal(text('r-document'), 'Vise');
  assert.equal(text('r-part'), 'Tab 3 of 5: Jaw');
  // One number, also when an earlier run saved a part of it.
  assert.equal(text('r-saved'), '13 of 312 documents');
  assert.ok(!shown('r-shapes-row') && !shown('r-history-time') && !shown('r-history-note'));
  // The row of the failed ones is there from the start, so nothing moves with the first one.
  assert.ok(shown('r-failed-row') && text('r-failed') === '0' && !a.el('r-failed-row').className);
  assert.equal(text('r-time-left') + ' ' + text('r-time-note'), 'Time left: shown after the first 25 documents');
  assert.equal(text('r-pause'), 'Pause');
  assert.ok(!shown('r-more') && !shown('r-browser'));
  assert.deepEqual(planOf(a), ['✓|Sign in to Onshape|done', '✓|Find your documents|done', '●|Save the documents|now', '○|Wait for Onshape|if needed', '○|Check the saved files|later', '○|Done|later']);
  assert.equal(a.active(), 'r-headline');
});

test('a design saved only up to its end mark never looks finished', async () => {
  const end_mark = 'Part 1: A STEP file from Onshape goes only as far as step 2 of 4, because the end mark in Onshape stands there. The saved history has the finished shape. For a STEP file of the whole part, drag the end mark to the end and export again.';
  const { a, send, text } = await running(undefined, { state: 'finished', step: 'done', saved: 2, skipped: 0, failed: 0, document: { n: 2, total: 2, name: 'Vise' }, part: null,
    documents: [{ name: 'Lamp', state: 'saved' }, { name: 'Vise', state: 'saved', end_mark }] });
  assert.equal(text('r-headline'), 'Saved, but the STEP files of 1 document stop early');
  assert.match(text('r-why'), /The saved histories have the finished shape/);
  assert.match(a.el('r-now').className, /some-failed/);
  const row = a.el('r-list').children[1];
  assert.equal(row.className, 'partly');
  assert.ok(row.children[1].children.some(part => part.textContent === end_mark));
  assert.equal(row.children[2].textContent, 'STEP in part');
  const mark = { type: 'end_mark', document: 'Vise', tab: 'Part 1', step: 2, steps: 4, link: 'x' };
  send(mark);
  assert.equal(a.el('o-marks').hidden, false);
  // Dragging the end mark does nothing for a revision that another design uses.
  send({ ...mark, tab: 'Part 2', link: 'https://cad.onshape.com/documents/0123456789abcdef01234567/m/r/e/gear' });
  const [own, used] = a.el('o-marks-list').children.map(row => row.textContent);
  // The same words as in the list of documents.
  assert.equal(own, 'Vise, ' + end_mark);
  assert.match(used, /Part 2: A STEP file from Onshape goes only as far as step 2 of 4, .*A version never changes/);
  assert.doesNotMatch(used, /drag the end mark/);
});

test('the time left is a range in one unit, and never a number before it is known', () => {
  const a = app();
  const left = eta => { a.context.view = { eta }; return a.run("timeRows(view).join(' ').trim()"); };
  assert.equal(left({ low_hours: 44, high_hours: 70, mostly_waiting: true }), 'Time left: about 1 to 3 days Most of it is waiting for Onshape');
  assert.equal(left({ low_hours: 2.4, high_hours: 4.3, mostly_waiting: false }), 'Time left: about 2 to 5 hours');
  assert.equal(left({ low_hours: 0.2, high_hours: 0.36, mostly_waiting: false }), 'Time left: about 10 to 25 minutes');
  assert.equal(left({ low_hours: 0.001, high_hours: 0.002, mostly_waiting: false }), 'Time left: about 5 minutes');
  assert.equal(left({ low_hours: 120, high_hours: 288, mostly_waiting: true, rough: true }), 'Time left: about 5 to 12 days This is a rough guess for now');
  a.context.view = { eta_after_break: true };
  assert.equal(a.run("timeRows(view).join(' ').trim()"), 'Time left: shown after Onshape’s first break');
});

test('shapes and histories have their own counts, times, and places in the plan', async () => {
  const shapes = { saved: 40, total: 312, done: false };
  const { a, send, text, shown } = await running(undefined, { shapes, tabs: [{ name: 'Plate', state: 'later', shape: true, kind: 'part_studio' }],
    documents: [{ name: 'Lamp', state: 'shape' }, { name: 'Vise', state: 'now' }] });
  assert.equal(text('r-headline'), 'Saving the shapes first');
  assert.match(text('r-why'), /only so many of them at a time, so a large account takes days/);
  assert.deepEqual(['r-shapes', 'r-saved-name', 'r-saved'].map(text), ['40 of 312 documents', 'History', '13 of 312 documents']);
  assert.equal(text('r-shapes-time') + ' ' + text('r-shapes-note'), 'Time left: shown after the first 10 shapes');
  assert.equal(text('r-history-time') + ' ' + text('r-history-note'), 'Time left: shown after Onshape’s first break');
  assert.ok(shown('r-shapes-row') && !shown('r-time'));
  assert.equal(a.el('r-list').children[0].children.map(said).join('|'), '◐|Lamp|shape saved');
  assert.equal(a.el('r-tabs').children[0].children[0].textContent, '◐');
  assert.ok(planOf(a).includes('●|Save the shapes, drawings, and files|now'));
  assert.ok(planOf(a).includes('○|Save the histories|later'));
  const eta = { low_hours: 5, high_hours: 9, mostly_waiting: false, rough: false };
  send({ ...VIEW, shapes: { ...shapes, eta }, eta: { low_hours: 120, high_hours: 288, mostly_waiting: true, rough: true } });
  assert.equal(text('r-shapes-time'), 'Time left: about 5 to 9 hours');
  assert.deepEqual(['r-history-time', 'r-history-note'].map(text), ['Time left: about 5 to 12 days', 'This is a rough guess for now']);
  send({ ...VIEW, shapes: { ...shapes, saved: 312, done: true }, state: 'waiting', wait: { kind: 'onshape' }, limits: [LIMIT], history: [{ at: 1, what: 'shape', name: 'Gear' }] });
  assert.match(text('r-why'), /The shapes are safe already\. The export goes on by itself\.$/);
  assert.ok(planOf(a).includes('✓|Save the shapes, drawings, and files|done'));
  // Used-up STEP files do not stop the histories, and the page says how many come each day.
  const step = { kind: 'step', left: 0, highest: 10, waiting: true, used_up: true, per_day: 90, a_day: 81, back_at: Date.now() + 7200000 };
  const days = { low_hours: 270, high_hours: 290, mostly_waiting: true, rough: false };
  send({ ...VIEW, shapes: { ...shapes, eta: days }, eta: days, limits: [step] });
  assert.equal(text('r-headline'), 'Saving the histories meanwhile');
  assert.match(text('r-why'), /CAD Lifeboat saves about 81 shapes and about 100 histories a day, because Onshape gives out only so many\. The shapes take longest, so this will take about 13 days, until around \w+ \d+\.$/);
  send({ ...VIEW, shapes: { ...shapes, eta: { ...days, high_hours: 200 } }, eta: days, limits: [step, { ...LIMIT, waiting: false, left: 50, per_day: 60, a_day: 54 }] });
  assert.match(text('r-why'), /about 81 shapes and about 54 histories a day, .*\. The histories take longest, so this will take about 13 days/);
  send({ ...VIEW, shapes: { ...shapes, eta: days }, eta: days, limits: [step, { ...LIMIT, waiting: false, left: 50, learned_seconds: 17100 }] });
  assert.match(text('r-why'), /about 81 shapes a day, .*\. The shapes take longest, so/);
  send({ ...VIEW, shapes: { ...shapes, eta: days }, eta: days, limits: [step] });
  // The headline, the plan, and the limits say the same.
  assert.ok(planOf(a).includes('◐|Save the shapes, drawings, and files|goes on after'));
  assert.ok(planOf(a).includes('●|Save the histories|now'));
  assert.equal(shown('r-limits-still') && text('r-limits-still'), 'Still saved meanwhile: histories, drawings, and files.');
  send({ ...VIEW, shapes: { ...shapes, eta: days }, eta: days, limits: [step, LIMIT] });
  assert.equal(text('r-headline'), 'Saving the rest meanwhile');
  assert.match(text('r-why'), /The histories need a break, too\./);
  assert.ok(planOf(a).includes('●|Save the shapes, drawings, and files|now'));
  assert.ok(planOf(a).includes('◐|Save the histories|goes on after'));
  assert.equal(text('r-limits-still'), 'Still saved meanwhile: drawings and files.');
  send({ ...VIEW, shapes, limits: [LIMIT] });
  assert.equal(text('r-limits-still'), 'Still saved meanwhile: shapes, drawings, and files.');
  send({ ...VIEW, shapes });
  // Its room stays.
  assert.ok(shown('r-limits-still') && text('r-limits-still') === '');
  send({ ...VIEW, shapes, state: 'waiting', wait: { kind: 'onshape' }, eta: days, limits: [step] });
  assert.equal(text('r-limits-still'), '');
  assert.equal(text('r-why').match(/about 81 shapes and/g).length, 1);
  send({ ...VIEW, shapes: { ...shapes, eta: days }, state: 'waiting', wait: { kind: 'onshape' }, eta: { ...days, rough: true }, limits: [{ ...step, per_day: undefined, a_day: undefined }] });
  assert.match(text('r-why'), /about 90 shapes and about 100 histories a day, .*\. The shapes take longest, so this will take about 13 days/);
  // The plan names the day when every document has something first, then that of everything.
  const planned = eta => { send({ ...VIEW, shapes: { ...shapes, eta: days }, eta: days, limits: [step], each_document: eta }); return shown('r-plan-dates') && text('r-plan-dates'); };
  assert.match(planned({ low_hours: 44, high_hours: 68, mostly_waiting: true, rough: true }), /^As a rough guess: around \w+ \d+, every document has at least one shape and one history\. Everything is saved around \w+ \d+\.$/);
  assert.equal(planned(undefined), false);
  // No time for the shapes alone: they fit into the day, and the histories are the reason.
  send({ ...VIEW, shapes, eta: days, limits: [step] });
  assert.match(text('r-why'), /The histories take longest, so/);
  // The 10 of a minute are never called the number of a day.
  send({ ...VIEW, shapes, state: 'waiting', wait: { kind: 'onshape' }, limits: [{ ...step, per_day: undefined }] });
  assert.match(text('r-why'), /only so many STEP files a day, and today’s are used up/);
  assert.doesNotMatch(text('r-why'), /10/);
  // Nothing is called safe while a shape is missing.
  send({ ...VIEW, shapes: { ...shapes, saved: 311, done: true } });
  assert.doesNotMatch(text('r-why'), /safe/);
  assert.equal(text('r-shapes-time') + ' ' + text('r-shapes-note'), 'Missing shapes are tried again with the history');
  send({ ...VIEW, shapes: { ...shapes, saved: 312, done: true }, history: [{ at: 1, what: 'shape', name: 'Gear' }] });
  assert.match(said(a.el('r-history').children[0].children[1]), /Saved the shape of Gear/);
  send({ ...VIEW, shapes: { ...shapes, saved: 312, done: true }, state: 'finished', step: 'done', saved: 312, skipped: 0 });
  assert.ok(!shown('r-shapes-row') && !shown('r-time'));
  assert.equal(text('r-headline'), 'All 312 documents saved');
});

test('the dates of an export of days count from one moment, and the first one fits its last day', () => {
  const a = app();
  const HOURS = 3600000, start = new Date(2026, 11, 22, 10).getTime();
  const dates = (view, now) => { a.context.view = view; a.context.at = now; return a.run('planDates(view, at)'); };
  const day = n => new Date(2026, 11, n).toLocaleDateString([], { month: 'long', day: 'numeric' });
  const time = high_hours => ({ low_hours: 0, high_hours, mostly_waiting: true, rough: false });
  const view = { state: 'sign_in', eta_at: start, each_document: time(48), eta: time(120) };
  // 48 and 120 hours after December 22, 10:00, also when the page is drawn 30 hours later.
  const words = `Around ${day(24)}, every document has at least one shape and one history. Everything is saved around ${day(27)}.`;
  assert.equal(dates(view, start), words);
  assert.equal(dates(view, start + 30 * HOURS), words);
  a.context.view = { ...view, limits: [{ kind: 'features', left: 0, highest: 100, per_day: 100, a_day: 90 }] };
  assert.equal(a.run('dayWords(view, at)'), ` Onshape allows about 100 features a day, and CAD Lifeboat stops at nine tenths of that. Everything should be saved around ${day(27)}.`);
  // 120 hours are 5 days. 30 hours later, 90 are left: 4 days, until the same date.
  a.context.view = { ...view, shapes: { done: false, eta: time(120) }, limits: [{ kind: 'step', per_day: 90, a_day: 81 }, { kind: 'features', per_day: 60, a_day: 54, learned_seconds: 86400 }] };
  assert.match(a.run('dayWords(view, at)'), new RegExp(`about 81 shapes and about 54 histories a day, .* about 4 days, until around ${day(27)}\\.$`));
  a.context.at = start;
  assert.match(a.run('dayWords(view, at)'), new RegExp(`about 5 days, until around ${day(27)}\\.$`));
  // The last day: 24 hours end on December 23, and 5 hours end today.
  assert.match(dates({ ...view, each_document: time(24) }, start), new RegExp(`^By ${day(23)}, every document has`));
  assert.match(dates({ ...view, each_document: time(5) }, start), /^By the end of today, every document has/);
  assert.match(dates({ ...view, each_document: { ...time(24), rough: true } }, start), new RegExp(`^As a rough guess: by ${day(23)}, every`));
  // The time for everything is not known: the first date stays.
  assert.equal(dates({ ...view, state: 'running', eta: undefined }, start), `Around ${day(24)}, every document has at least one shape and one history.`);
  assert.equal(dates({ ...view, state: 'finished' }, start), '');
});

test('the focus ring on the sign-in band has a contrast of at least 3 to 1', () => {
  const color = (theme, name) => theme.match(new RegExp(`--${name}: (#[0-9a-f]{6})`))[1];
  const light = hex => [1, 3, 5].map(i => parseInt(hex.slice(i, i + 2), 16) / 255)
    .map(c => c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4)
    .reduce((sum, c, i) => sum + c * [0.2126, 0.7152, 0.0722][i], 0);
  const ring = css.match(/\.r-now\.is-sign_in :focus-visible:not\(h3\) \{ outline: 3px solid var\(--([\w-]+)\)/)[1];
  const band = css.match(/\.r-now\.is-sign_in \{ background: var\(--([\w-]+)\); \}/)[1];
  const themes = css.split('prefers-color-scheme: dark');
  for (const theme of [themes[0], themes[1]]) {
    const [low, high] = [light(color(theme, ring)), light(color(theme, band))].sort((a, b) => a - b);
    assert.ok((high + 0.05) / (low + 0.05) >= 3);
  }
});

test('a wait says why, counts down to the next try, and stands in the plan', async () => {
  const { a, text, shown } = await running(undefined, { state: 'waiting', waits: 1, wait: { kind: 'onshape', until: '2026-12-22T15:40:00Z', per_round: 90 } });
  assert.equal(text('r-headline'), 'Waiting for Onshape');
  assert.match(text('r-why'), /about 90 tabs at a time.*goes on by itself/);
  const next = seconds => { a.run(`renderSeconds(Date.parse('2026-12-22T15:40:00Z') - ${seconds * 1000})`); return [text('r-more-name'), text('r-more-number')].join('|'); };
  assert.match(next(7200), /^Next try at .*\d:\d\d.*\|2:00:00$/);
  assert.match(next(5400), /\|1:30:00$/);
  assert.match(next(720), /\|12:00$/);
  assert.match(next(42), /\|0:42$/);
  assert.match(next(-5), /\|0:00$/);
  assert.deepEqual(['r-doing', 'r-step'].map(text), ['Onshape', 'Waiting']);
  assert.ok(planOf(a).includes('◐|Save the documents|goes on after'));
  assert.ok(planOf(a).includes('●|Wait for Onshape, 1×|now'));
});

test('the check of the saved files stands in the plan, and the end shows its result', async () => {
  const check = { n: 4, total: 9, files: 12, not_right: 0 };
  const { a, send, text, shown } = await running(undefined, { step: 'check', part: undefined, check });
  assert.equal(text('r-headline'), 'Checking the saved files');
  assert.equal(text('r-document'), '312 documents');
  assert.equal(text('r-part'), 'Checking tab 4 of 9');
  assert.ok(!shown('r-time'));
  assert.ok(planOf(a).includes('✓|Save the documents|done'));
  assert.ok(planOf(a).includes('●|Check the saved files|now'));
  // A file that was not right is saved again: the check comes once more afterwards.
  send({ ...VIEW, check: { ...check, n: 9, not_right: 2 } });
  assert.ok(planOf(a).includes('○|Check the saved files|later'));
  send({ ...VIEW, state: 'finished', step: 'done', part: undefined, saved: 312, check: { n: 2, total: 2, files: 1234, not_right: 2 } });
  assert.ok(planOf(a).includes('✓|Check the saved files (1234 files checked, 2 not right)|done'));
  assert.match(text('r-why'), /Saved files: 1234 files checked, 2 not right; those were saved once more\./);
});

const LIMIT = { kind: 'features', left: 0, highest: 100, waiting: true };
// A name on one line stands in two parts, with the whole of it as the tooltip.
const said = node => node.children?.[0]?.className === 'cut' ? node.children[0].title : node.title || node.textContent;
const limitsOf = a => a.el('r-limit-list').children.map(row => row.children.map(part => part.textContent).filter(Boolean).join('|'));

test('a wait says which limit it is, and only what was measured about it', async () => {
  const wait = { kind: 'onshape', per_round: 90 };
  const { send, text } = await running(undefined, { state: 'waiting', wait, limits: [LIMIT] });
  assert.equal(text('r-why'), 'Onshape lets CAD Lifeboat read the features of about 100 Part Studios, then it needs a break. The export goes on by itself.');
  const why = learned_seconds => { send({ ...VIEW, state: 'waiting', wait, limits: [{ ...LIMIT, learned_seconds }] }); return text('r-why'); };
  assert.match(why(17100), /then it needs a break of up to 5 hours\./);
  assert.match(why(2000), /then it needs a break of up to 35 minutes\./);
  for (const kind of ['features', 'featurescript', 'body_details', 'sketches', 'step', 'assembly', 'drawing', 'other', 'new']) {
    send({ ...VIEW, state: 'waiting', wait, limits: [{ ...LIMIT, kind }] });
    assert.match(text('r-why'), /^Onshape lets CAD Lifeboat .* about 100 .*, then it needs a break\. /, kind);
  }
});

test('the limits show what is left, and a time only when it is known', async () => {
  const back = new Date(2026, 11, 22, 21, 30).getTime();
  const { a, send, shown, text } = await running(undefined, { limits: [
    { kind: 'sketches', left: 500, highest: 500 }, { kind: 'features', left: 25, highest: 100, back_at: Date.now() + 9e6 }, { kind: 'step', left: 0, highest: 60 }, { kind: 'drawing' }] });
  assert.ok(shown('r-limits'));
  // Always in the same order, whatever is left of them.
  const rows = limitsOf(a);
  assert.deepEqual(rows, ['Features|25 of 100 left', 'Sketches|500 of 500 left', 'STEP files|used up, back later']);
  assert.match(a.el('r-limit-list').children[0].title, /^Features: 25 of 100 left; more at about .*\d:\d\d/);
  assert.equal(a.el('r-limit-list').children[2].title, 'STEP files: used up, back later; not known when yet');
  a.context.back = back;
  a.run("renderLimits([{ kind: 'features', left: 0, highest: 100, back_at: back }], { state: 'running' }, back - 1000)");
  assert.match(limitsOf(a)[0], /\|used up, back .*9:30/);
  // The panel is there from the start to the end of the export, and says why it is empty.
  send(VIEW);
  assert.ok(shown('r-limits') && shown('r-limits-none') && !limitsOf(a).length);
  send({ ...VIEW, state: 'finished', step: 'done', part: undefined });
  assert.ok(!shown('r-limits'));
  assert.match(css, /\.r-limits \{[^}]*height: 236px/);
});

test('the tabs of the current document stand with their kind and state, and the page works without them', async () => {
  const tabs = [{ name: 'Plate', state: 'saved', kind: 'part_studio' }, { name: 'Jaw', state: 'now', kind: 'assembly' }, { name: 'Sheet', state: 'later', kind: 'drawing' }];
  const { a, send, shown, text } = await running(undefined, { tabs });
  assert.deepEqual(a.el('r-tabs').children.map(row => row.children[0].textContent + said(row.children[1]) + ' ' + row.children[2].textContent), ['✓Plate Part Studio', '●Jaw assembly', '○Sheet drawing']);
  assert.equal(a.el('r-tabs').children[1].children[2].children[0].textContent, ', now');
  assert.equal(text('r-part'), 'Tab 3 of 5');
  send(VIEW);
  assert.ok(!shown('r-tabs'));
  assert.equal(text('r-part'), 'Tab 3 of 5: Jaw');
});

test('only the rows that changed are touched', async () => {
  const documents = Array.from({ length: 1000 }, (_, i) => ({ name: 'D' + i, state: i ? 'later' : 'now' }));
  const { a, send } = await running(undefined, { documents });
  const before = a.el('r-list').children;
  const nodes = [...before], parts = before.map(row => row.children);
  send({ ...VIEW, documents: documents.map((d, i) => ({ ...d, state: i === 0 ? 'saved' : i === 1 ? 'now' : 'later' })) });
  const after = a.el('r-list').children;
  assert.ok(after.every((row, i) => row === nodes[i]));
  assert.deepEqual(after.flatMap((row, i) => row.children === parts[i] ? [] : [i]), [0, 1]);
});

test('the list follows the current document until the person scrolls away', async () => {
  const documents = Array.from({ length: 50 }, (_, i) => ({ name: 'D' + i, state: i < 20 ? 'saved' : i === 20 ? 'now' : 'later' }));
  const { a, send, shown } = await running(undefined, { documents });
  const list = a.el('r-list');
  list.clientHeight = 200;
  list.children.forEach((row, i) => Object.assign(row, { offsetTop: 30 * i, offsetHeight: 30 }));
  const next = n => send({ ...VIEW, documents: documents.map((d, i) => ({ ...d, state: i < n ? 'saved' : i === n ? 'now' : 'later' })) });
  next(21);
  assert.equal(list.scrollTop, 19 * 30);
  list.scroll();
  assert.ok(!shown('r-follow'));
  list.scrollTop = 0;
  list.scroll();
  next(22);
  assert.equal(list.scrollTop, 0);
  assert.ok(shown('r-follow'));
  a.el('r-follow').click();
  assert.equal(list.scrollTop, 20 * 30);
  assert.ok(!shown('r-follow'));
  // With room for two rows, the current one is still one of them.
  list.clientHeight = 60;
  next(23);
  assert.equal(list.scrollTop, 22 * 30);
});

test('only a running export makes the page wide', async () => {
  const { a } = await running();
  const wide = () => a.el('page').classList.contains('run-page');
  assert.ok(wide());
  a.run("show('home')");
  assert.ok(!wide());
  a.run("show('onshape')");
  assert.ok(wide());
});

test('no connection is its own reason', async () => {
  const { text } = await running(undefined, { state: 'waiting', wait: { kind: 'network' } });
  assert.equal(text('r-headline'), 'Waiting for the internet');
  assert.deepEqual(['r-doing', 'r-step', 'r-more-name', 'r-more-number'].map(text), ['The internet', 'Waiting', 'Next try', 'within 1 min']);
});

test('a disk that is away or full is a wait of its own, with what to do', async () => {
  const waits = [
    ['disk_gone', 'The backup folder cannot be reached', 'Waited for your backup disk, 2 minutes'],
    ['disk_full', 'Free some space to go on', 'Waited for free space, 2 minutes'],
    ['disk_unwritable', 'Your backup folder takes no files', 'Waited for a folder that takes files, 2 minutes'],
  ];
  for (const [kind, headline, waited] of waits) {
    const { a, send, text, shown } = await running(undefined, { state: 'waiting', waits: 1, wait: { kind, since: T } });
    a.run(`renderSeconds(${T + 65000})`);
    assert.equal(text('r-headline'), headline);
    assert.match(text('r-why'), /Everything saved so far stays.* goes on by itself\.$/);
    assert.match(a.el('r-step-row').title, /^Waiting since .*, 1 minute 5 seconds so far$/);
    assert.match(text('r-doing'), /^(Your backup|Free space)/);
    assert.deepEqual(['r-step', 'r-time-so-far', 'r-more-name', 'r-more-number'].map(text), ['Waiting', '1:05', 'Next try', 'within 1 min']);
    assert.equal(text('r-leave-line'), 'The export goes on by itself when the disk is ready.');
    assert.ok(shown('r-stop') && shown('r-pause'));
    // It does not wait for Onshape, and the plan does not say so.
    assert.ok(planOf(a).some(row => row.includes('Wait for Onshape')) && !planOf(a).some(row => row.startsWith('●|Wait for Onshape')));
    send({ ...VIEW, history: [{ at: T, what: 'waited', detail: kind, seconds: 120 }] });
    assert.equal(text('r-headline'), 'Saving your documents');
    assert.equal(said(a.el('r-history').children[0].children[1]), waited);
  }
});

// The line "Right now", at a second of the test's own clock. T is when the work began.
const T = Date.parse('2026-12-22T15:00:00Z');
async function watching(now, view) {
  const run = await running(undefined, view);
  if (now) run.send({ type: 'now', doing: 'load_step', since: T, heard: T, answered: false, bytes: 0, attempt: 1, attempts: 5, gives_up: T + 60000, retry_at: null, found: null, ...now });
  return { ...run, at: seconds => { run.a.run(`calm = null; renderSeconds(${T + seconds * 1000})`); return run.a.el('r-step-row').title; } };
}

test('the page says what is done right now and counts every second by itself', async () => {
  const { a, send, at, text, shown } = await watching({ bytes: 3565158, heard: T + 11000 });
  assert.equal(at(12), 'Downloading the STEP file of Jaw: 3.4 MB, 12 seconds');
  assert.equal(at(13), 'Downloading the STEP file of Jaw: 3.4 MB, 13 seconds');
  assert.deepEqual(['r-doing', 'r-step', 'r-time-so-far', 'r-more-name', 'r-more-number', 'r-last', 'r-last-when'].map(text), ['Vise', 'Saving', '0:13', 'Received', '3.4 MB', '', '']);
  assert.ok(shown('r-rows'));
  const says = now => { send({ type: 'now', since: T, heard: T + 39000, answered: true, bytes: 0, attempt: 1, attempts: 5, ...now }); return at(40); };
  assert.equal(says({ doing: 'make_step' }), 'Onshape is making the STEP file of Jaw: 40 seconds so far; big parts take a few minutes');
  assert.equal(says({ doing: 'make_assembly' }), 'Onshape is making the STEP file of the assembly Jaw: 40 seconds so far; big parts take a few minutes');
  assert.equal(says({ doing: 'tabs' }), 'Looking at what is in Vise: 40 seconds');
  for (const doing of ['sign_in', 'list', 'document', 'tabs', 'geometry', 'make_step', 'load_step', 'make_assembly', 'load_assembly', 'make_drawing', 'load_drawing', 'file', 'connect']) {
    assert.doesNotMatch(says({ doing }), /Working with Onshape|undefined|null/, doing);
  }
  // Long work still shows its seconds, and the line ends with the export.
  assert.equal(at(3725), 'Checking the connection to Onshape: 1 h 2 min 5 s');
  send({ ...VIEW, state: 'finished', step: 'done', part: undefined });
  a.run(`renderSeconds(${T})`);
  assert.ok(!shown('r-rows'));
});

test('the seconds are not read aloud, the headline is', () => {
  assert.match(html, /id="r-rows"[^>]*aria-live="off"/);
  const spoken = html.split('id="r-now"')[1].split('</div>')[0];
  assert.match(spoken, /aria-live="polite"[\s\S]*r-headline/);
  assert.doesNotMatch(spoken, /r-doing/);
});

test('no answer for 30 seconds is said, with the next try and its number', async () => {
  const { send, at } = await watching({});
  assert.equal(at(29), 'Downloading the STEP file of Jaw: 29 seconds');
  assert.equal(at(45), 'No answer from Onshape for 45 seconds. Trying again in 15 seconds (try 2 of 5)');
  assert.equal(at(61), 'No answer from Onshape for 1 minute 1 second. Trying again now (try 2 of 5)');
  const last = { type: 'now', doing: 'load_step', since: T, heard: T, answered: false, attempt: 5, attempts: 5, gives_up: T + 60000 };
  send(last);
  assert.equal(at(45), 'No answer from Onshape for 45 seconds. This is the last try; it ends in 15 seconds');
  // An answered one waits for nobody, and a new byte ends the silence.
  send({ ...last, answered: true });
  assert.doesNotMatch(at(45), /No answer/);
  send({ ...last, heard: T + 40000, bytes: 2097152 });
  assert.equal(at(45), 'Downloading the STEP file of Jaw: 2.0 MB, 45 seconds');
  send({ ...last, attempt: 1, attempts: 4, retry_at: T + 49000 });
  assert.equal(at(45), 'The connection to Onshape failed. Trying again in 4 seconds (try 2 of 4)');
});

test('nothing slides, and nothing is promised for shortly', () => {
  const code = css + ['app.js', 'run.js', 'check.js', 'index.html'].map(name => fs.readFileSync(__dirname + '/' + name, 'utf8')).join('');
  assert.doesNotMatch(code, /indeterminate|slide|\bshortly\b/);
});

test('looking for documents shows how many were found and no bar', async () => {
  const { a, send, at } = await watching({ doing: 'list', found: 214, answered: true }, { step: 'count', part: undefined, document: { n: 0, total: 214, name: '' }, saved: 0, skipped: 0 });
  assert.equal(at(8), 'Looking for your documents: 214 found so far, 8 seconds');
  assert.equal(a.el('r-all.progress').hidden, true);
  // Afterwards the bar moves by what is saved: a failure does not move it.
  send({ ...VIEW, document: { ...VIEW.document, total: 100 }, saved: 30, skipped: 10, failed: 20 });
  assert.equal(a.el('r-all.progress').hidden, false);
  assert.equal(a.el('r-all.fill').style.width, '40%');
});

test('the last saved tab and what happened stand on the page, newest first', async () => {
  const history = [
    { at: T, what: 'saved', name: 'P05f' }, { at: T - 1, what: 'failed', name: 'P04', detail: 'It has an error in Onshape.' },
    { at: T - 2, what: 'waited', detail: 'onshape', seconds: 720 }, { at: T - 3, what: 'tried_again' }, { at: T - 4, what: 'signed_in' },
    { at: T - 5, what: 'sign_in_needed' }, { at: T - 6, what: 'browser_opened' }, { at: T - 7, what: 'held', detail: 'Paused by a test on this computer' },
    ...Array.from({ length: 15 }, () => ({ at: T - 9, what: 'saved', name: 'Old' })),
  ];
  const { a, at, text, shown } = await watching({}, { last_saved: { name: 'P05f', at: T }, history });
  at(125);
  assert.deepEqual(['r-last', 'r-last-when'].map(text), ['P05f', '2 min ago']);
  at(0);
  assert.equal(text('r-last-when'), 'just now');
  assert.ok(shown('r-happened'));
  const rows = a.el('r-history').children;
  assert.equal(rows.length, 20);
  assert.deepEqual(rows.slice(0, 8).map(row => said(row.children[1])), ['Saved P05f', 'Could not save P04: It has an error in Onshape.', 'Waited for Onshape, 12 minutes', 'Tried again', 'You signed in to Onshape', 'Onshape asked for your sign-in', 'Opened the browser window again', 'Paused by a test on this computer']);
  assert.equal(rows[1].children[1].children[2].textContent, ': It has an error in Onshape.');
  assert.match(rows[0].children[2].textContent, /\d:\d\d/);
});

test('every wait says since when, and a pause by another program is never called the internet', async () => {
  const { send, at, text } = await watching(null, { state: 'waiting', wait: { kind: 'held', since: T, reason: 'Paused by a test on this computer' } });
  assert.match(at(245), /^Waiting since .*\d:\d\d.*, 4 minutes 5 seconds so far$/);
  assert.equal(text('r-headline'), 'Paused by a test on this computer');
  assert.deepEqual(['r-doing', 'r-more-name'].map(text), ['Another program', 'Goes on after that program']);
  send({ ...VIEW, state: 'waiting', wait: { kind: 'held', since: T, reason: 'Paused by a test on this computer', until: '2026-12-22T15:20:00Z' } });
  at(245);
  assert.match(text('r-more-name') + '|' + text('r-more-number'), /^Goes on at .*\|15:55$/);
  send({ ...VIEW, state: 'sign_in', history: [{ at: T, what: 'sign_in_needed' }] });
  assert.equal(at(65), 'Waiting for your sign-in, 1 minute 5 seconds so far');
});

test('after Pause the line shows what is still being finished, then since when it is paused', async () => {
  const { a, send, at } = await watching({ bytes: 1048576 });
  await a.el('r-pause').click();
  assert.equal(at(5), 'Downloading the STEP file of Jaw: 1.0 MB, 5 seconds');
  send({ type: 'now', doing: 'load_step', since: T, heard: T, answered: true, attempt: 1, attempts: 5 });
  a.run(`runPausedAt = ${T}`);
  assert.match(at(70), /^Paused by you since .*, 1 minute 10 seconds so far$/);
});

test('Pause and Resume act at once and never stop the export', async () => {
  const { a, calls, send, text } = await running();
  await a.el('r-pause').click();
  assert.equal(text('r-headline'), 'Paused');
  assert.equal(text('r-pause'), 'Resume');
  // The export still finishes what it was doing, and says so; the page stays paused.
  send({ ...VIEW, part: { n: 4, total: 5, name: 'Screw' } });
  assert.equal(text('r-headline'), 'Paused');
  await a.el('r-pause').click();
  assert.equal(text('r-headline'), 'Saving your documents');
  assert.deepEqual(JSON.parse(JSON.stringify(calls.filter(([cmd]) => ['onshape_pause', 'onshape_stop'].includes(cmd)))), [['onshape_pause', { paused: true }], ['onshape_pause', { paused: false }]]);
});

test('a pause that did not work is not shown as one', async () => {
  const { a, text } = await running(async cmd => { if (cmd === 'onshape_pause') throw Error('Unavailable'); return true; });
  await a.el('r-pause').click();
  assert.equal(text('r-headline'), 'Saving your documents');
  assert.match(text('r-pause-hint'), /did not work/);
});

test('a stop that takes long says why, and what else works', async () => {
  const { a, send, text } = await running();
  const usual = text('r-stop-hint');
  const slow = () => [...a.timers.values()].filter(timer => timer.ms === 10000);
  await a.el('r-stop').click();
  assert.equal(text('r-stop-hint'), 'Stopping…');
  assert.equal(slow().length, 1);
  slow()[0].fn();
  assert.match(text('r-stop-hint'), /may not be answering\. You can also close CAD Lifeboat/);
  assert.ok(a.el('r-stop').disabled);
  send({ type: 'ended', state: 'canceled', message: 'Stopped.' });
  assert.equal(slow().length, 0);
  await a.run("startOnshape({links: ['x'], outputDir: '/exports', step: true, slow: false, waitForAllowance: true})");
  assert.equal(text('r-stop-hint'), usual);
  assert.ok(!a.el('r-stop').disabled);
});

test('a stop that did not work can be tried again', async () => {
  const { a, text } = await running(async cmd => { if (cmd === 'onshape_stop') throw Error('Unavailable'); return true; });
  await a.el('r-stop').click();
  assert.match(text('r-stop-hint'), /did not work/);
  assert.ok(!a.el('r-stop').disabled);
  assert.ok(![...a.timers.values()].some(timer => timer.ms === 10000));
});

test('a needed sign-in offers the browser window', async () => {
  const { a, calls, shown, text } = await running(async cmd => cmd !== 'onshape_show_browser', { state: 'sign_in' });
  assert.equal(text('r-headline'), 'Sign in to Onshape again');
  assert.match(text('r-why'), /^The export waits here and loses nothing\./);
  assert.match(text('r-why'), /Everything saved so far stays\. .* goes on by itself\./);
  assert.ok(shown('r-browser') && !shown('r-pause'));
  await a.el('r-browser').click();
  assert.ok(calls.some(([cmd]) => cmd === 'onshape_show_browser'));
  assert.match(text('r-browser-hint'), /not open yet/);
});

test('the page says why the export did not sign in by itself', async () => {
  for (const [note, why] of [['not_saved', /no saved password for Onshape yet\. .* choose Save/], ['not_taken', /won’t try it again/], ['elsewhere', /a page other than Onshape’s own/]]) {
    const { shown, text } = await running(undefined, { state: 'sign_in', sign_in_note: note });
    assert.match(text('r-why'), why);
    assert.match(text('r-why'), /loses nothing\. .* goes on by itself\./);
    assert.ok(shown('r-browser'));
  }
  const first = await running(undefined, { state: 'sign_in', step: 'sign_in', sign_in_note: 'not_saved' });
  assert.match(first.text('r-why'), /^Sign in once .* choose Save\. .* never reads it\.$/);
});

test('signing in again by itself is on, follows the app, and is saved there', async () => {
  const calls = [];
  const with_ = answer => app(async (cmd, args) => { if (cmd === 'onshape_sign_in_again') { calls.push(plain(args)); return answer(args); } return {}; });
  const a = with_(() => true);
  await new Promise(setImmediate);
  assert.equal(a.el('o-sign-in').checked, true);
  a.el('o-sign-in').checked = false;
  await a.el('o-sign-in').change();
  assert.deepEqual(calls, [{}, { on: false }]);
  assert.match(a.el('o-more-changed').textContent, /sign in yourself/);
  const b = with_(() => false);
  await new Promise(setImmediate);
  assert.equal(b.el('o-sign-in').checked, false);
  const c = with_(args => { if ('on' in args) throw Error('The disk is full.'); return true; });
  await new Promise(setImmediate);
  c.el('o-sign-in').checked = false;
  await c.el('o-sign-in').change();
  await new Promise(setImmediate);
  assert.equal(c.el('o-sign-in').checked, true);
  assert.match(c.el('o-message').textContent, /disk is full/);
});

test('another account than at the start is named as the reason', async () => {
  const { shown, text } = await running(undefined, { state: 'sign_in', other_account: true });
  assert.equal(text('r-headline'), 'Another account is signed in');
  assert.match(text('r-why'), /sign in with the one you used at the start/);
  assert.ok(shown('r-browser'));
});

test('a Windows folder is shown the way the person chose it', async () => {
  const { a, send, text } = await running();
  a.context.folder = '\\\\?\\C:\\Exports\\Onshape';
  a.run('runFolder = folder');
  send({ ...VIEW, state: 'finished', step: 'done', part: undefined, saved: 312, failed: 0 });
  send({ type: 'ended', state: 'done', message: '' });
  assert.equal(text('r-folder'), 'C:\\Exports\\Onshape');
});

test('the end lists what is missing and why, and Try again starts the same export', async () => {
  const { a, calls, send, shown, text } = await running();
  send({ ...VIEW, state: 'finished', step: 'done', part: undefined, saved: 309, failed: 1, waits: 2 });
  send({ type: 'ended', state: 'failed', message: 'Saved 309 tabs; 1 could not be saved.' });
  assert.equal(text('r-headline'), '311 of 312 documents saved');
  assert.equal(text('r-all-title'), 'Not saved completely');
  const seen = () => a.el('r-list').children.filter(row => !row.hidden);
  assert.equal(seen().length, 1);
  assert.equal(said(seen()[0].children[1]), 'Clip');
  assert.equal(seen()[0].children[1].children[1].textContent, 'It has an error in Onshape.');
  a.el('r-show-all').click();
  assert.equal(seen().length, 3);
  assert.equal(a.el('r-show-all').attrs['aria-pressed'], 'true');
  assert.equal(text('r-folder'), '/exports');
  assert.ok(shown('r-more') && !shown('r-pause') && !shown('r-stop') && !shown('r-foot') && shown('r-again'));
  assert.ok(planOf(a).every(row => row.endsWith('done')));
  const starts = () => calls.filter(([cmd]) => cmd === 'onshape_start').length;
  assert.equal(starts(), 1);
  await a.el('r-again').click();
  await new Promise(setImmediate);
  assert.equal(starts(), 2);
});

test('a stopped export says so, keeps its reason, and can go on', async () => {
  for (const [ended, why] of [[{ state: 'canceled', message: 'Stopped.' }, /Everything saved so far/], [{ state: 'failed', message: 'The output disk is full.' }, /output disk is full/]]) {
    const { a, calls, send, text } = await running();
    send({ type: 'ended', ...ended });
    assert.equal(text('r-headline'), 'Stopped: 13 of 312 documents saved');
    assert.match(text('r-why'), why);
    assert.equal(text('r-pause'), 'Resume');
    await a.el('r-pause').click();
    await new Promise(setImmediate);
    assert.equal(calls.filter(([cmd]) => cmd === 'onshape_start').length, 2);
    assert.ok(!calls.some(([cmd]) => cmd === 'onshape_pause'));
  }
});

test('the page uses no words of a programmer', () => {
  const page = html.split('id="o-view"')[1].split('id="o-run"')[0] + fs.readFileSync(__dirname + '/run.js', 'utf8').replace(/\/\/.*$/gm, '');
  for (const word of [/\brequests?\b(?=[^(]*['’])/i, /\bbundle/i, /\bAPI\b/, /allowance/i]) assert.doesNotMatch(page.replace(/lastRequest/g, ''), word);
});

test('an export that was running when the app closed goes on by itself, paused if it was', async () => {
  for (const paused of [false, true]) {
    const calls = [];
    const saved = { links: ['a', 'b'], outputDir: '/exports', step: true, slow: true, waitForAllowance: true };
    const a = app(async (cmd, args) => { calls.push([cmd, args]); return cmd === 'onshape_unfinished' ? { ...saved, paused } : {}; });
    for (let i = 0; i < 5; i++) await new Promise(setImmediate);
    const sent = JSON.parse(JSON.stringify(calls));
    assert.deepEqual(sent.filter(([cmd]) => cmd === 'onshape_start'), [['onshape_start', saved]]);
    assert.equal(sent.filter(([cmd]) => cmd === 'onshape_pause').length, paused ? 1 : 0);
    assert.equal(a.el('onshape').hidden, false);
    assert.equal(a.el('o-links').value, 'a\nb');
  }
});

test('after a restart nothing starts while an empty folder is where the disk belongs', async () => {
  const calls = [];
  const saved = { links: ['a'], outputDir: '/exports', step: true, slow: false, waitForAllowance: true };
  const a = app(async cmd => { calls.push(cmd); return cmd === 'onshape_unfinished' ? { ...saved, paused: false, away: true } : {}; });
  for (let i = 0; i < 5; i++) await new Promise(setImmediate);
  assert.ok(!calls.includes('onshape_start'));
  assert.match(a.el('o-message').textContent, /is not in its folder now/);
});

test('after a restart the export waits longer than an hour for its disk, leaves the page alone, and then goes on', async () => {
  const calls = [];
  let away = true;
  const saved = { links: ['a'], outputDir: '/exports', step: true, slow: false, waitForAllowance: true };
  const a = app(async cmd => { calls.push(cmd); return cmd === 'onshape_unfinished' ? { ...saved, paused: false, ...(away && { away }) } : {}; });
  const settled = async () => { for (let i = 0; i < 5; i++) await new Promise(setImmediate); };
  // The newest timer of a minute is the next look.
  const minute = async () => {
    const [id, look] = [...a.timers].filter(([, timer]) => timer.ms === 60000).at(-1);
    a.timers.delete(id);
    look.fn();
    await settled();
  };
  await settled();
  a.el('o-links').value = 'typed meanwhile';
  for (let i = 0; i < 90; i++) await minute();
  assert.ok(!calls.includes('onshape_start'));
  assert.equal(a.el('o-links').value, 'typed meanwhile');
  away = false;
  await minute();
  assert.equal(calls.filter(cmd => cmd === 'onshape_start').length, 1);
  assert.equal(a.el('o-links').value, 'a');
});

test('without an unfinished export the app opens on its first page', async () => {
  const calls = [];
  const a = app(async cmd => { calls.push(cmd); return cmd === 'onshape_unfinished' ? null : {}; });
  for (let i = 0; i < 5; i++) await new Promise(setImmediate);
  assert.ok(!calls.includes('onshape_start'));
  assert.equal(a.el('onshape').hidden, true);
});

// An unfinished Onshape export is remembered across restarts.
const UNFINISHED = 'onshape-unfinished';
const LINK = 'https://cad.onshape.com/documents/0123456789abcdef01234567/w/0123456789abcdef01234567';
const linkRequest = (over = {}) => ({ links: [LINK], outputDir: '/exports', step: false, drawings: true, slow: true, waitForAllowance: false, ...over });
const record = (request = linkRequest(), over = {}) => JSON.stringify({ version: 1, lastRan: Date.UTC(2026, 11, 20, 12), request, ...over });
const stored = storage => storage.has(UNFINISHED) ? JSON.parse(storage.get(UNFINISHED)) : null;
async function reopened(storage, invoke = async () => ({}), history) {
  const calls = [];
  const a = app(async (cmd, args) => { calls.push([cmd, plain(args ?? {})]); return invoke(cmd, args); }, undefined, history, storage);
  await a.run('eventsReady');
  a.starts = () => calls.filter(c => c[0] === 'onshape_start').map(c => c[1]);
  return a;
}
let sequence = 0;
const send = (a, event, output_dir = '/exports') => a.run('receiveOrdered(' + JSON.stringify({ sequence: ++sequence, output_dir, event }) + ')');
async function exporting(storage, request = linkRequest()) {
  const a = await reopened(storage);
  await a.run('startOnshape(' + JSON.stringify(request) + ')');
  send(a, { type: 'started', documents: request.allDocuments ? [] : [LINK] }, request.outputDir);
  return a;
}

test('an unfinished export shows one line with its time, and never starts by itself', async () => {
  const a = await reopened(new Map([[UNFINISHED, record()]]));
  await new Promise(setImmediate);
  assert.equal(a.el('unfinished').hidden, false);
  const when = new Date(Date.UTC(2026, 11, 20, 12)).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' });
  assert.equal(a.el('unfinished-text').textContent, 'An Onshape export (1 link) into /exports was not finished. It last ran on ' + when + '.');
  assert.deepEqual(a.starts(), []);
  assert.equal(a.run('onshapeRunning'), false);
  const none = await reopened(new Map());
  assert.equal(none.el('unfinished').hidden, true);
});

test('Resume after a restart sends the same request, for links and for all documents', async () => {
  const requests = [linkRequest(), linkRequest({ links: [], allDocuments: true, step: true, slow: false }),
    linkRequest({ links: [], allDocuments: true, drawings: false, waitForAllowance: true }),
    linkRequest({ links: [], allDocuments: true, allWorkspaces: true }),
    linkRequest({ folders: false })];
  for (const request of requests) {
    const storage = new Map();
    await exporting(storage, request);
    const a = await reopened(storage);
    if (request.allDocuments) assert.match(a.el('unfinished-text').textContent, request.allWorkspaces ? /\(all documents you own, with their other workspaces\)/ : /\(all documents you own\)/);
    await a.el('unfinished-resume').click();
    assert.deepEqual(a.starts(), [request]);
    assert.equal(a.el('unfinished').hidden, true);
    assert.equal(a.el('onshape').hidden, false);
    assert.equal(a.el('o-run').hidden, false);
  }
});

test('the request is stored when the export starts, with checked links instead of the pasted text', async () => {
  const storage = new Map();
  const a = await reopened(storage);
  await a.run('startOnshape(' + JSON.stringify(linkRequest({ links: ['password hunter2 ' + LINK + '?token=abc'], cookie: 'abc' })) + ')');
  assert.equal(stored(storage), null);
  send(a, { type: 'started', documents: [LINK] });
  assert.deepEqual(stored(storage).request, linkRequest());
  assert.doesNotMatch(storage.get(UNFINISHED), /hunter2|token|cookie|abc"/);
});

test('a stored request without the choice of other workspaces, or for links, leaves them out', async () => {
  for (const request of [linkRequest({ links: [], allDocuments: true }), linkRequest({ allWorkspaces: true }), linkRequest({ links: [], allDocuments: true, allWorkspaces: 'yes' })]) {
    const a = await reopened(new Map([[UNFINISHED, record(request)]]));
    await a.el('unfinished-resume').click();
    assert.equal('allWorkspaces' in a.starts()[0], false);
  }
});

test('only a finished export is forgotten; canceled, failed, and closed ones are kept', async () => {
  for (const [state, kept] of [['done', false], ['canceled', true], ['failed', true], [null, true]]) {
    const storage = new Map();
    const a = await exporting(storage);
    if (state) send(a, { type: 'ended', state });
    assert.equal(storage.has(UNFINISHED), kept, String(state));
    assert.equal(a.el('unfinished').hidden, true, 'the result panel has its own Resume');
    const next = await reopened(storage);
    assert.equal(next.el('unfinished').hidden, !kept, String(state));
  }
});

test('folders that did not open keep Resume and the unfinished request, and what was saved is counted', async () => {
  const storage = new Map();
  const request = linkRequest({ links: [], allDocuments: true });
  const a = await exporting(storage, request);
  const missing = '2 folders could not be opened, so documents in them may be missing. Export those documents with their links.';
  send(a, { type: 'listed', documents: 4, not_owned: 0, trashed: 0, folders: 5, folders_not_opened: 2 });
  send(a, { type: 'finished', saved: 3, failed: 0, skipped: 1, renamed: 0, folders_not_opened: 2 });
  send(a, { type: 'ended', state: 'failed', message: 'Saved 3 tabs. ' + missing + ' Run it again to retry.' });
  assert.equal(a.el('o-step-text').textContent, 'Error: 3 saved, 0 failed, 1 already saved. ' + missing + ' Run it again to retry.');
  assert.equal(a.el('o-resume').hidden, false);
  assert.deepEqual(stored(storage).request, request);
  const next = await reopened(storage);
  assert.equal(next.el('unfinished').hidden, false);
});

test('the time of the last run moves on while the export runs', async () => {
  const storage = new Map();
  const a = await exporting(storage);
  storage.set(UNFINISHED, record());
  a.run('touchUnfinished()');
  assert.ok(stored(storage).lastRan > Date.UTC(2026, 11, 20, 12));
  assert.deepEqual(stored(storage).request, linkRequest());
});

test('Dismiss forgets the export and moves focus to the heading', async () => {
  const storage = new Map([[UNFINISHED, record()]]);
  const a = await reopened(storage);
  a.el('unfinished-dismiss').focus();
  await a.el('unfinished-dismiss').click();
  assert.equal(storage.has(UNFINISHED), false);
  assert.equal(a.el('unfinished').hidden, true);
  assert.equal(a.active(), 'homeh1, h2');
  assert.deepEqual(a.starts(), []);
  const locked = { get: () => record(), set() {}, delete() { throw Error('locked'); } };
  const b = await reopened(locked);
  await b.el('unfinished-dismiss').click();
  assert.equal(b.el('unfinished').hidden, false);
  assert.equal(b.el('unfinished-message').textContent, 'Error: This could not be dismissed. Try again.');
});

test('Home names a newer version once, and stays quiet without one', async () => {
  const page = 'https://github.com/cad-lifeboat/lifeboat/releases/tag/v9.0.0';
  const opened = [];
  const a = app(async (cmd, args) => {
    if (cmd === 'open_link') opened.push(args.url);
    return cmd === 'newer_version' ? { version: '9.0.0', page } : {};
  });
  a.el('newer').hidden = true;
  await new Promise(setImmediate);
  assert.equal(a.el('newer').hidden, false);
  assert.match(a.el('newer-text').textContent, /^CAD Lifeboat 9\.0\.0 is out\./);
  a.el('newer-open').click();
  assert.deepEqual(opened, [page]);
  for (const answer of [async () => null, async () => { throw 'offline'; }]) {
    const b = app(async cmd => cmd === 'newer_version' ? answer() : {});
    b.el('newer').hidden = true;
    await new Promise(setImmediate);
    assert.equal(b.el('newer').hidden, true);
  }
});

test('a refused Resume says why, keeps the line, and creates nothing', async () => {
  const reasons = ['The folder "/Volumes/Backup/Designs" is not there. Reconnect its drive, or choose another folder.',
    'An export is already running for this folder. Wait for it to finish, or stop it.', 'Line 1 is not an Onshape document link.'];
  for (const reason of reasons) {
    const storage = new Map([[UNFINISHED, record()]]);
    const used = new Set();
    const a = await reopened(storage, async cmd => { used.add(cmd); if (cmd === 'onshape_start') throw reason; return {}; });
    await a.el('unfinished-resume').click();
    assert.equal(a.el('unfinished').hidden, false);
    assert.equal(a.el('unfinished-message').textContent, 'Error: ' + reason);
    assert.equal(a.el('unfinished-message').attrs.role, 'alert');
    assert.equal(a.active(), 'unfinished-resume');
    assert.equal(storage.get(UNFINISHED), record());
    assert.equal(a.run('onshapeRunning'), false);
    assert.deepEqual([...used], ['app_info', 'newer_version', 'onshape_sign_in_again', 'onshape_unfinished', 'onshape_start']);
  }
});

test('a running export hides the line, and a double Resume starts one export', async () => {
  const history = { request: { documents: [LINK], output_dir: '/exports', step: false, drawings: true, slow: true, wait_for_allowance: false },
    events: [{ sequence: 1, output_dir: '/exports', event: { type: 'started', documents: [LINK] } }] };
  const storage = new Map([[UNFINISHED, record()]]);
  const a = await reopened(storage, undefined, history);
  assert.equal(a.el('unfinished').hidden, true);
  assert.equal(storage.get(UNFINISHED), record(), 'a replayed start changes nothing');
  await a.el('unfinished-resume').click();
  assert.deepEqual(a.starts(), []);
  const b = await reopened(storage);
  b.el('unfinished-resume').click();
  b.el('unfinished-resume').click();
  await new Promise(setImmediate);
  assert.equal(b.starts().length, 1);
});

test('two app windows: a line that is out of date starts and removes nothing', async () => {
  const storage = new Map([[UNFINISHED, record()]]);
  const a = await reopened(storage);
  storage.delete(UNFINISHED);
  await a.el('unfinished-resume').click();
  assert.deepEqual(a.starts(), []);
  assert.equal(a.el('unfinished').hidden, true);
  assert.equal(a.active(), 'homeh1, h2');

  storage.set(UNFINISHED, record());
  const b = await reopened(storage);
  const other = record(linkRequest({ outputDir: '/other' }));
  storage.set(UNFINISHED, other);
  b.el('unfinished-dismiss').click();
  assert.equal(storage.get(UNFINISHED), other);
  assert.match(b.el('unfinished-text').textContent, /into \/other /);

  // The end of this window's run leaves the other window's export alone.
  const c = await exporting(new Map());
  c.run('localStorage.setItem(' + JSON.stringify(UNFINISHED) + ',' + JSON.stringify(other) + ')');
  send(c, { type: 'ended', state: 'done' });
  assert.equal(c.run('readUnfinished().request.outputDir'), '/other');
});

test('a job from another program is not remembered and does not forget the export', async () => {
  const storage = new Map([[UNFINISHED, record()]]);
  const a = await reopened(storage);
  for (const state of ['running', 'done']) {
    a.run('receiveOrdered(' + JSON.stringify({ sequence: ++sequence, job: 'j', output_dir: '/exports', event: { type: 'job_status', status: { state, saved: [] } } }) + ')');
  }
  assert.equal(storage.get(UNFINISHED), record());
  a.el('o-again').click();
  assert.equal(a.el('unfinished').hidden, false);
});

test('damaged, older, and newer stored exports are ignored without an error', async () => {
  const bad = ['', '{', 'null', '[]', '7', '"text"', '{}', record(undefined, { version: 0 }), record(undefined, { version: 2 }),
    record(undefined, { version: undefined }), record(undefined, { lastRan: 'yesterday' }), record(undefined, { lastRan: 1e300 }),
    record(null), record(linkRequest({ links: [] })), record(linkRequest({ links: [1] })), record(linkRequest({ links: 'x' })),
    record(linkRequest({ outputDir: '' })), record(linkRequest({ step: 'yes' })), record(linkRequest({ waitForAllowance: undefined }))];
  for (const value of bad) {
    const storage = new Map([[UNFINISHED, value]]);
    const a = await reopened(storage);
    assert.equal(a.el('unfinished').hidden, true, value);
    assert.equal(a.el('o-message').textContent, '', value);
    assert.equal(storage.get(UNFINISHED), value);
  }
});

test('storage that cannot be used does not stop an export', async () => {
  const fail = () => { throw Error('permission denied'); };
  const a = await exporting({ get: fail, set: fail, delete: fail });
  send(a, { type: 'ended', state: 'done' });
  assert.equal(a.run('onshapeRunning'), false);
  assert.equal(a.el('unfinished').hidden, true);
});

test('Windows long folder names from a reload match the stored folder', async () => {
  const a = app();
  for (const [long, short] of [['\\\\?\\D:\\Exports', 'D:\\Exports'], ['\\\\?\\UNC\\server\\share', '\\\\server\\share'], ['/exports', '/exports']]) {
    assert.equal(a.run('plainFolder(' + JSON.stringify(long) + ')'), short);
  }
});

test('the line has names, live text, and room for long folder names', async () => {
  const line = html.match(/<div id="unfinished"[\s\S]*?<\/div>\s*<\/div>/)[0];
  assert.match(line, /class="panel info" role="region" aria-label="Unfinished Onshape export" hidden/);
  assert.match(line, /id="unfinished-text" role="status" aria-live="polite"/);
  assert.match(line, /id="unfinished-message"[^>]*role="status" aria-live="polite"/);
  assert.deepEqual([...line.matchAll(/<button id="([^"]+)" type="button" aria-describedby="unfinished-text">([^<]+)</g)].map(m => [m[1], m[2]]),
    [['unfinished-resume', 'Resume'], ['unfinished-dismiss', 'Dismiss']]);
  assert.doesNotMatch(line, /tabindex/);
  assert.ok(html.indexOf('id="unfinished"') < html.indexOf('id="home"'));
  assert.match(css, /\.panel, \.message[^{]*\{ overflow-wrap: anywhere; \}/);
  const folder = '/' + 'long'.repeat(100);
  const a = await reopened(new Map([[UNFINISHED, record(linkRequest({ outputDir: folder }))]]));
  assert.ok(a.el('unfinished-text').textContent.includes(folder));
});

test('every failed item stays listed with document, tab, and reason after days of failures', async () => {
  const failed = Array.from({ length: 700 }, (_, i) => ({ sequence: i + 2, output_dir: '/exports',
    event: { type: 'failed_item', document: 'Document ' + i, tab: i % 2 ? 'Tab ' + i : '', reason: 'Reason ' + i + '.', link: 'link-' + i } }));
  const history = { request: null, events: [
    { sequence: 1, output_dir: '/exports', event: { type: 'started' } }, ...failed,
    { sequence: 5000, output_dir: '/exports', event: { type: 'error', plain: 'Only the newest error.' } },
    { sequence: 5001, output_dir: '/exports', event: { type: 'ended', state: 'failed', message: 'Some failed. Run it again.' } },
  ] };
  const a = app(undefined, undefined, history);
  const rows = [];
  a.el('o-failed-list').appendChild = row => rows.push(row);
  await a.run('eventsReady');
  assert.equal(rows.length, 700);
  assert.equal(rows[0].textContent, 'Document 0: Reason 0.');
  assert.equal(rows[699].textContent, 'Document 699, Tab 699: Reason 699.');
  assert.equal(rows[699].title, 'link-699');
  assert.equal(a.el('o-failed').hidden, false);
  assert.equal(a.run('onshapeRunning'), false);
});

test('a new run starts with an empty list of failed items', () => {
  const a = app();
  a.run('beginRun(null)');
  assert.equal(a.el('o-failed').hidden, true);
  a.run("handleEvent({type:'failed_item', document:'<b>D</b>', tab:'T', reason:'No.', link:''})");
  assert.equal(a.el('o-failed').hidden, false);
  a.el('o-failed-list').textContent = 'old rows';
  a.run('beginRun(null)');
  assert.equal(a.el('o-failed').hidden, true);
  assert.equal(a.el('o-failed-list').textContent, '');
  assert.match(html, /id="o-failed" hidden/);
  assert.match(html, /lifeboat-onshape-failed\.txt/);
});

test('progress without a known total says how many items are done and claims no share', () => {
  const a = app();
  a.run('beginRun(null)');
  a.run("handleEvent({type:'progress', n:3, total:0})");
  assert.equal(a.el('o-run.progress-text').textContent, '3 items so far');
  assert.equal(a.el('o-run.bar').attrs['aria-valuenow'], undefined);
  assert.equal(a.el('o-run.bar').hidden, true);
  a.run("handleEvent({type:'progress', n:4, total:8})");
  assert.equal(a.el('o-run.progress-text').textContent, '4 of 8 items');
  assert.equal(a.el('o-run.bar').hidden, false);
  assert.equal(a.el('o-run.bar').attrs['aria-valuenow'], '50');
});

test('the note beside the checkbox says which workspaces of each document are saved', () => {
  assert.match(html, /id="o-all-hint"[^>]*>[^<]*Company documents and other workspaces \(branches\) are under More options/i);
});

// ---- all documents I own, on the page of a running export and after a restart ----
const ALL = { links: [], outputDir: '/chosen', step: false, drawings: false, slow: true, waitForAllowance: true, allDocuments: true, allWorkspaces: true };

test('all documents start with no second click, and the end says what was left out', async () => {
  const calls = [];
  const a = app(async cmd => { calls.push(cmd); return true; });
  await a.run('eventsReady');
  await new Promise(setImmediate);
  a.run("show('onshape')");
  await a.run('startOnshape(' + JSON.stringify(ALL) + ')');
  const send = event => a.run('handleEvent(' + JSON.stringify(event) + ')');
  const before = { ...VIEW, step: 'count', document: undefined, part: undefined, saved: 0, skipped: 0, failed: 0, documents: [] };
  send(before);
  send({ type: 'listed', documents: 12, not_owned: 0, trashed: 0, folders: 3, folders_not_opened: 1 });
  assert.equal(a.el('r-headline').textContent, 'Finding your documents');
  assert.equal(a.el('r-pause').hidden, false);
  assert.equal(a.el('r-stop').hidden, false);
  assert.equal(calls.filter(cmd => cmd === 'onshape_start').length, 1);
  send({ ...before, step: 'save', document: { n: 0, total: 12, name: '' } });
  assert.equal(a.run("cutShown.get('r-document')"), '12 documents');
  send({ ...VIEW, state: 'finished', step: 'done', part: undefined, saved: 12, skipped: 0, failed: 0, document: { n: 12, total: 12, name: 'Vise' } });
  send({ type: 'finished', saved: 30, failed: 0, skipped: 0, renamed: 0, folders_not_opened: 1, not_saved: { feature_studio: 2 } });
  send({ type: 'ended', state: 'failed', message: 'Saved 30 tabs. 1 folder could not be opened.' });
  assert.equal(a.el('r-headline').textContent, 'Not everything was saved');
  assert.match(a.el('r-why').textContent, /1 folder could not be opened/);
});

test('an export of all documents goes on after a restart with the same choices and folder', async () => {
  const calls = [];
  const saved = { ...ALL };
  const a = app(async (cmd, args) => { calls.push([cmd, args]); return cmd === 'onshape_unfinished' ? { ...saved, paused: false } : {}; });
  for (let i = 0; i < 5; i++) await new Promise(setImmediate);
  assert.deepEqual(JSON.parse(JSON.stringify(calls.filter(([cmd]) => cmd === 'onshape_start'))), [['onshape_start', saved]]);
  assert.equal(a.el('o-all').checked, true);
  assert.equal(a.el('o-workspaces').checked, true);
  assert.equal(a.el('o-folder').value, '/chosen');
});

test('a restart while the documents are counted goes on by itself, with nothing to agree to', async () => {
  const calls = [];
  const a = app(async (cmd, args) => { calls.push([cmd, args]); return cmd === 'onshape_unfinished' ? { ...ALL, paused: false } : {}; });
  for (let i = 0; i < 5; i++) await new Promise(setImmediate);
  assert.equal(calls.filter(([cmd]) => cmd === 'onshape_start').length, 1);
  a.run("handleEvent({type:'listed', documents:3, not_owned:0, trashed:0, folders:0, folders_not_opened:0})");
  assert.doesNotMatch(a.el('o-step-text').textContent, /Nothing is exported yet/);
});

test('the page says when an export ends, and what a wait is for', () => {
  assert.match(html, /The export ends early only when you press Stop, when the disk is full, when the folder cannot be written/);
  const a = app();
  for (const [kind, headline] of [['list', /list of documents/], ['refused', /next try/]]) {
    const words = a.run("runWords(" + JSON.stringify({ state: 'waiting', wait: { kind }, saved: 0, skipped: 0, failed: 0 }) + ")");
    assert.match(words[0], headline);
  }
});

test('the first sign-in is not said to be one that Onshape has ended', () => {
  const a = app();
  // The overview of a first run while the browser waits for the sign-in: nothing is found yet.
  const why = a.run("runWords({ state: 'sign_in', step: 'sign_in', saved: 0, skipped: 0, failed: 0 })[1]");
  assert.doesNotMatch(why, /has ended your sign-in/);
});

test('Dismiss also stops what would start the export at the next login', async () => {
  const used = [];
  const a = await reopened(new Map([[UNFINISHED, record()]]), async cmd => { used.push(cmd); return {}; });
  await a.el('unfinished-dismiss').click();
  assert.equal(used.filter(cmd => cmd === 'onshape_forget_unfinished').length, 1);
});

// "Choose documents", with a fake of the fragment the page uses.
function picker(found, more = async () => ({})) {
  const calls = [];
  const events = {};
  const a = app(async (cmd, args) => {
    calls.push([cmd, args ? plain(args) : {}]);
    return cmd === 'onshape_list_documents' ? found() : more(cmd, args);
  }, async (name, fn) => { events[name] = fn; return () => {}; });
  a.context.document.createDocumentFragment = () => ({ children: [], append(node) { this.children.push(node); } });
  for (const id of ['o-docs-body', 'o-docs-export', 'o-docs-newest-field']) a.el(id).hidden = true;
  a.el('o-docs').hidden = true;
  vm.runInContext(fs.readFileSync(__dirname + '/choose.js', 'utf8'), a.context);
  a.el('o-folder').value = '/out';
  const names = () => a.el('o-docs-list').children[0].children.map(li => li.children[0].children[1].textContent);
  const rows = () => a.run('picking.rows');
  const started = () => calls.filter(c => c[0] === 'onshape_start').map(c => c[1]);
  const finish = async () => { await a.run('eventsReady'); await new Promise(setImmediate); };
  return { a, calls, events, names, rows, started, finish };
}
const listed = {
  folders_not_opened: 0,
  documents: [
    { id: 'aa', name: 'Bracket', modified: '2026-01-01', saved: true },
    { id: 'bb', name: 'Gear box', modified: '2026-03-01', saved: false },
    { id: 'cc', name: 'gear cover' },
  ],
};

test('the page has the button beside All documents, and the list in the Onshape screen', () => {
  assert.match(html, /All documents I own<\/label>\s*<button id="o-pick" type="button">Choose documents<\/button>/);
  assert.match(html, /<div id="o-docs" class="panel" role="region" aria-labelledby="o-docs-title" hidden>/);
  assert.match(html, /<script src="run\.js"><\/script>\s*<script src="choose\.js"><\/script>/);
  assert.match(html, /<span class="label">Search by name<\/span>\s*<input id="o-docs-search" type="search"/);
});

test('Choose documents lists without exporting, and Export leaves the unchecked ones out', async () => {
  const p = picker(async () => listed);
  await p.a.el('o-pick').click();
  assert.equal(p.a.el('o-docs').hidden, false);
  assert.equal(p.a.el('o-form').hidden, true);
  assert.deepEqual(p.calls.find(c => c[0] === 'onshape_list_documents')[1], { outputDir: '/out', slow: false });
  assert.equal(p.started().length, 0);
  assert.deepEqual(p.names(), ['Bracket', 'Gear box', 'gear cover']);
  assert.ok(p.rows().every(row => row.box.checked));
  assert.deepEqual(p.rows().map(row => row.li.children[0].children[2]?.textContent), ['Has saved files', 'Nothing saved yet', undefined]);
  assert.equal(p.a.el('o-docs-export').textContent, 'Export 3 documents');

  // Searching narrows the list and what the two buttons change.
  p.a.el('o-docs-search').value = 'GEAR';
  p.a.el('o-docs-search').input();
  assert.deepEqual(p.rows().map(row => row.li.hidden), [true, false, false]);
  assert.equal(p.a.el('o-docs-uncheck').textContent, 'Uncheck shown');
  p.a.el('o-docs-uncheck').click();
  assert.equal(p.a.el('o-docs-count').textContent, '1 of 3 documents chosen, 2 shown. Takes less than an hour.');
  assert.equal(p.a.el('o-docs-export').textContent, 'Export 1 document');

  assert.equal(p.a.el('o-docs-newest-field').hidden, false);
  p.a.el('o-docs-newest').checked = true;
  p.a.el('o-docs-newest').change();
  assert.deepEqual(p.names(), ['Gear box', 'Bracket', 'gear cover']);

  p.a.el('o-docs-export').click();
  await p.finish();
  assert.equal(p.a.el('o-docs').hidden, true);
  const [start] = p.started();
  assert.equal(start.allDocuments, true);
  assert.deepEqual(start.links, []);
  assert.deepEqual(start.skipDocuments, ['bb', 'cc']);
  assert.equal(start.newestFirst, true);
});

test('with every document checked the request is that of All documents, and none cannot start', async () => {
  const p = picker(async () => ({ folders_not_opened: 0, documents: [{ id: 'cc', name: 'gear cover' }] }));
  await p.a.el('o-pick').click();
  assert.equal(p.a.el('o-docs-newest-field').hidden, true);
  p.a.el('o-docs-uncheck').click();
  assert.equal(p.a.el('o-docs-export').disabled, true);
  p.a.el('o-docs-export').click();
  assert.equal(p.a.el('o-docs').hidden, false);
  assert.equal(p.a.el('o-form').hidden, true);
  p.a.el('o-docs-check').click();
  p.a.el('o-docs-export').click();
  await p.finish();
  const [start] = p.started();
  assert.equal('skipDocuments' in start, false);
  assert.equal('newestFirst' in start, false);
});

test('closing while the list is read stops it, and Start waits for it to end', async () => {
  let reply;
  const p = picker(() => new Promise(r => reply = r));
  const opened = p.a.el('o-pick').click();
  p.events['onshape-list']({ payload: { type: 'sign_in_needed' } });
  assert.match(p.a.el('o-docs-status').textContent, /Sign in to Onshape/);
  let prevented = false;
  await p.a.el('o-docs').keydown({ key: 'Escape', preventDefault() { prevented = true; } });
  // So the page's own handler does not also leave the screen.
  assert.equal(prevented, true);
  assert.equal(p.a.el('o-form').hidden, false);
  assert.equal(p.a.el('o-docs').hidden, true);
  assert.ok(p.calls.some(c => c[0] === 'onshape_stop'));
  assert.equal(p.a.el('o-start').disabled, true);
  reply(listed);
  await opened;
  assert.equal(p.a.el('o-start').disabled, false);
  assert.equal(p.a.el('o-pick').disabled, false);
  assert.equal(p.started().length, 0);
});

test('a list that cannot be read says why', async () => {
  const p = picker(async () => { throw 'An export is already running.'; });
  await p.a.el('o-pick').click();
  assert.match(p.a.el('o-docs-status').textContent, /already running/);
  assert.equal(p.a.el('o-docs-export').hidden, true);
  assert.equal(p.a.el('o-docs-cancel').textContent, 'Close');
});

test('Resume and a restart keep the chosen documents', async () => {
  const storage = new Map();
  const request = { links: [], outputDir: '/out', step: true, drawings: true, slow: false, waitForAllowance: true, allDocuments: true, skipDocuments: ['bb'], newestFirst: true };
  const a = app(undefined, undefined, undefined, storage);
  a.run(`storeUnfinished(${JSON.stringify(request)})`);
  assert.deepEqual(plain(a.run('readUnfinished().request')), request);
  a.run('renderUnfinished()');
  assert.match(a.el('unfinished-text').textContent, /the documents you chose/);
  const history = {
    request: { documents: [], output_dir: '/out', step: true, drawings: true, slow: false, wait_for_allowance: true, all_documents: true, skip_documents: ['bb'], newest_first: true },
    events: [],
  };
  const reloaded = app(undefined, undefined, history);
  await reloaded.run('eventsReady');
  assert.deepEqual(plain(reloaded.run('lastRequest.skipDocuments')), ['bb']);
  assert.equal(reloaded.run('lastRequest.newestFirst'), true);
});

test('5,000 documents are listed and searched', async () => {
  const documents = Array.from({ length: 5000 }, (_, n) => ({ id: 'id' + n, name: 'Part ' + n }));
  const p = picker(async () => ({ folders_not_opened: 0, documents }));
  await p.a.el('o-pick').click();
  p.a.el('o-docs-search').value = 'part 4999';
  p.a.el('o-docs-search').input();
  assert.match(p.a.el('o-docs-count').textContent, /^5000 of 5000 documents chosen, 1 shown\. Takes roughly /);
});

// ---- check a saved backup (check.js) ----
const REQUEST = { links: [], outputDir: '/backup', step: true, drawings: true, slow: false, waitForAllowance: true, allDocuments: true };
const found = (over = {}) => ({ list: 'read', total: 3, checked: 3, bad: [], moved: false, rename_pending: false, stopped: false, not_checked: 0, folders_not_opened: 0, ...over });
const gone = { file: 'Bracket - Part Studio 1.step', fault: 'missing', uploaded: false, replaced: true };
const flipped = { file: 'a - b - c.onshape-bundle', fault: 'damaged', uploaded: false, replaced: false };

async function checked(result, storage = new Map(), pages = {}) {
  const calls = [];
  const a = app(async (cmd, args) => {
    calls.push([cmd, plain(args || {})]);
    if (cmd === 'choose_folder') return '/backup';
    if (cmd === 'onshape_check') { if (result instanceof Error) throw result; return result; }
    if (cmd === 'onshape_history_pages') { if (pages instanceof Error) throw pages; return pages; }
    return {};
  }, async () => () => {}, undefined, storage);
  const rows = [];
  a.el('c-list').appendChild = row => rows.push(row);
  await a.run('eventsReady');
  await a.el('c-choose').click();
  return { a, calls, rows: () => rows.map(row => row.textContent) };
}

test('a check of a good folder says so and offers no export', async () => {
  const { a, calls } = await checked(found());
  assert.deepEqual(calls.find(([cmd]) => cmd === 'onshape_check')[1], { folder: '/backup' });
  assert.equal(a.el('c-text').textContent, 'All 3 files are right.');
  assert.equal(a.el('c-again').hidden, true);
  assert.equal(a.el('c-advice').hidden, true);
  assert.equal(a.el('c-list').hidden, true);
  assert.equal(a.el('c-choose').disabled, false);
  assert.equal(a.el('c-stop').hidden, true);
  assert.ok(!calls.some(([cmd]) => cmd === 'onshape_start'));
});

test('export again is offered only with the last request of that folder, and sends it', async () => {
  const none = await checked(found({ bad: [gone] }));
  assert.match(none.a.el('c-text').textContent, /2 of 3 files are right\. 1 is missing\./);
  assert.match(none.a.el('c-advice').textContent, /saves the missing ones.*Start an export/);
  assert.equal(none.a.el('c-again').hidden, true);

  const storage = new Map([['onshape-requests', JSON.stringify([{ ...REQUEST, outputDir: '/backup/' }])]]);
  const known = await checked(found({ bad: [gone] }), storage);
  assert.equal(known.a.el('c-again').hidden, false);
  await known.a.el('c-again').click();
  assert.deepEqual(known.calls.find(([cmd]) => cmd === 'onshape_start')[1], { ...REQUEST, outputDir: '/backup/' });
});

test('a moved folder is repaired where it is now', async () => {
  const { a, rows } = await checked(found({ bad: [gone, flipped], moved: true }));
  const advice = a.el('c-advice').textContent;
  assert.match(advice, /saves the missing ones/);
  assert.match(advice, /Start an export of the same documents into this folder/);
  assert.match(advice, /Move them out of the folder \(do not delete them\)/);
  assert.doesNotMatch(advice, /put the folder back/);
  assert.deepEqual(rows().map(row => /\(move it first\)$/.test(row)), [false, true]);
  assert.equal(a.el('c-again').hidden, true);
});

test('a folder without a list, and files an export keeps get no button', async () => {
  const storage = () => new Map([['onshape-requests', JSON.stringify([REQUEST])]]);
  for (const [result, advice] of [
    [found({ bad: [flipped] }), /Move them out of the folder \(do not delete them\)/],
    [found({ list: 'missing', bad: [{ ...flipped, replaced: false }] }), /into a new folder/],
  ]) {
    const { a } = await checked(result, storage());
    assert.equal(a.el('c-again').hidden, true);
    assert.match(a.el('c-advice').textContent, advice);
    assert.doesNotMatch(a.el('c-advice').textContent, /saves the missing/);
  }
  const without = await checked(found({ list: 'missing', not_checked: 2 }));
  assert.match(without.a.el('c-notes').textContent, /no list of saved files.*cannot tell whether a file is missing[\s\S]*2 other files were not checked/);
});

const PAGES = { histories: 3, made: 2, already_there: 1, kept: 0, not_made: [], folders_not_opened: 0, overview_waits: false, stopped: false };

test('pages to read the histories are offered only where one is missing, and made with one click', async () => {
  const none = await checked(found({ without_page: 0 }));
  assert.equal(none.a.el('c-pages').hidden, true);
  assert.equal(none.a.el('c-pages-hint').hidden, true);
  const renaming = await checked(found({ without_page: 2, rename_pending: true }));
  assert.equal(renaming.a.el('c-pages').hidden, true);

  const { a, calls } = await checked(found({ without_page: 2 }), undefined, PAGES);
  assert.equal(a.el('c-pages').hidden, false);
  assert.match(a.el('c-pages-hint').textContent, /^2 saved histories have no page to read yet\./);
  assert.ok(!calls.some(([cmd]) => cmd === 'onshape_history_pages'));
  await a.el('c-pages').click();
  assert.deepEqual(calls.find(([cmd]) => cmd === 'onshape_history_pages')[1], { folder: '/backup' });
  assert.match(a.el('c-pages-text').textContent, /^2 pages were made\. .*\.history\.html.* 1 was there already\.$/);
  // The result of the check stays.
  assert.equal(a.el('c-text').textContent, 'All 3 files are right.');
  assert.equal(a.el('c-pages').hidden, true);
  assert.equal(a.el('c-stop').hidden, true);
  assert.equal(a.el('c-choose').disabled, false);
});

test('a short history without a page gets both offers', async () => {
  const storage = new Map([['onshape-requests', JSON.stringify([REQUEST])]]);
  const { a } = await checked(found({ short_histories: 1, without_page: 1 }), storage, { ...PAGES, made: 1, already_there: 0 });
  assert.equal(a.el('c-again').hidden, false);
  assert.equal(a.el('c-pages').hidden, false);
  await a.el('c-pages').click();
  assert.match(a.el('c-pages-text').textContent, /^1 page was made\./);
  // The history is still short, and an export still completes it.
  assert.match(a.el('c-text').textContent, /1 design history is incomplete/);
  assert.equal(a.el('c-again').hidden, false);
});

test('a folder that could not be opened keeps the pages from being called complete', async () => {
  const { a } = await checked(found({ without_page: 1 }), undefined, { ...PAGES, made: 0, already_there: 3, folders_not_opened: 1 });
  await a.el('c-pages').click();
  assert.equal(a.el('c-pages-text').textContent, 'Every history that was found has its page already. 1 folder inside could not be opened.');
  assert.equal(a.el('c-pages-text').classList.contains('ok'), false);
});

test('pages that could not be made are named, and work that ended early is offered again', async () => {
  const bad = { ...PAGES, made: 0, already_there: 0, kept: 1, overview_waits: true,
    not_made: [{ file: 'Bad.onshape-bundle', reason: 'The saved history is damaged, so it cannot be read.' }] };
  const { a } = await checked(found({ without_page: 1 }), undefined, bad);
  const rows = [];
  a.el('c-list').appendChild = row => rows.push(row.textContent);
  await a.el('c-pages').click();
  assert.match(a.el('c-pages-text').textContent, /^Error: 1 page of your own was left as it is\. 1 page could not be made\. The overview gets its links/);
  assert.deepEqual(rows, ['Bad.onshape-bundle: The saved history is damaged, so it cannot be read.']);
  assert.equal(a.el('c-list').hidden, false);
  assert.equal(a.el('c-pages').hidden, true);

  for (const pages of [{ ...PAGES, stopped: true }, new Error('An export is using this folder.')]) {
    const again = await checked(found({ without_page: 1 }), undefined, pages);
    await again.a.el('c-pages').click();
    assert.match(again.a.el('c-pages-text').textContent, /^(Stopped\. 2 pages were made|Error: An export is using this folder)/);
    assert.equal(again.a.el('c-pages').hidden, false);
    assert.equal(again.a.el('c-choose').disabled, false);
  }
});

test('a file is named by document and tab only when the name can be read one way', () => {
  const a = app();
  assert.equal(a.run(`checkName(${JSON.stringify(gone)})`), 'Document “Bracket”, tab “Part Studio 1”, file Bracket - Part Studio 1.step');
  assert.equal(a.run(`checkName(${JSON.stringify(flipped)})`), flipped.file);
  const inFolder = { ...gone, file: 'Bracket/workspace b - Part Studio 1.step' };
  assert.equal(a.run(`checkName(${JSON.stringify(inFolder)})`), inFolder.file);
  assert.equal(a.run(`checkName(${JSON.stringify({ ...gone, uploaded: true })})`), gone.file);
});

test('a refused check shows why, and a started export is remembered for its folder', async () => {
  const { a } = await checked(new Error('An export is using this folder.'));
  assert.match(a.el('c-text').textContent, /^Error: An export is using this folder\./);
  assert.equal(a.el('c-choose').disabled, false);

  const storage = new Map();
  const b = app(async () => ({}), undefined, undefined, storage);
  await b.run(`startOnshape(${JSON.stringify(REQUEST)})`);
  assert.deepEqual(JSON.parse(storage.get('onshape-requests')), [REQUEST]);
});

test('a history that ends at the end mark is never shown as all right', async () => {
  for (const [count, words] of [[1, /1 design history is incomplete/], [2, /2 design histories are incomplete/]]) {
    const { a } = await checked(found({ short_histories: count }));
    assert.match(a.el('c-text').textContent, words);
    assert.equal(a.el('c-text').classList.contains('ok'), false);
    assert.match(a.el('c-text').textContent, /^Checked 3 files\. None is missing or damaged\./);
    assert.match(a.el('c-advice').textContent, /Another export into this folder with this version/);
    assert.match(a.el('c-advice').textContent, /Start an export of the same documents into this folder/);
  }
  const old = await checked(found({ short_older_histories: 2 }));
  assert.ok(old.a.el('c-text').classList.contains('ok'));
  assert.match(old.a.el('c-notes').textContent, /2 histories of earlier revisions lack/);
  const { a } = await checked(found({ list: 'none', short_histories: 1 }));
  assert.match(a.el('c-advice').textContent, /export the same documents into a new folder/);
});

test('unreadable lists report the checked count without calling the whole backup right', async () => {
  for (const over of [{ list: 'unreadable' }, { lists_unreadable: 1 }]) {
    const { a } = await checked(found(over));
    assert.match(a.el('c-text').textContent, /list of saved files could not be read/);
    assert.match(a.el('c-text').textContent, /Not everything could be checked/);
    assert.match(a.el('c-text').textContent, /Checked 3 files/);
    assert.doesNotMatch(a.el('c-text').textContent, /All|The file is right/);
    assert.equal(a.el('c-text').classList.contains('ok'), false);
  }
  const { a } = await checked(found({ list: 'unreadable', checked: 0, total: 0 }));
  assert.match(a.el('c-text').textContent, /Checked 0 files/);
  assert.doesNotMatch(a.el('c-text').textContent, /list.*empty/);
});

test('a stopped or partly read folder gets no all-files claim', async () => {
  for (const over of [{ stopped: true, checked: 1 }, { checked: 2 }, { folders_not_opened: 1 }, { not_checked: 1 }]) {
    const { a } = await checked(found(over));
    assert.doesNotMatch(a.el('c-text').textContent, /All|The file is right/);
  }
});

test('a disk that does not answer shows why and leaves the next check available', async () => {
  const { a } = await checked(new Error('The backup disk does not answer. Check the disk, or the connection to the network folder, then check again. Nothing was changed.'));
  assert.match(a.el('c-text').textContent, /disk does not answer/);
  assert.equal(a.el('c-choose').disabled, false);
  assert.equal(a.el('c-stop').hidden, true);
});

// ---- the page of a running Fusion export (fusion-run.js) ----
const FT = Date.parse('2026-11-23T09:30:00Z');
function fusionPage() {
  const a = app();
  a.el('fusion').hidden = false;
  a.el('f-view').hidden = true;
  const step = (agent, job, result, now = FT) => {
    Object.assign(a.context, { agent, job, result, now });
    a.run(`renderAgent(agent); renderFusionJob(job, now); renderFusionResult(result); fusionRun(now)`);
  };
  return { a, step, text: id => a.el(id).textContent, shown: id => !a.el(id).hidden };
}
const fvBusy = busy => ({ state: 'running', version: '0.8.0', busy });
const JOB = { done: 120, total: 480, failed: 0, started: '2026-11-23T09:00:00Z', updated: '2026-11-23T09:29:50Z',
  step: { step: 'step', started: FT / 1000 - 65, minutes_left: 125 } };
const DONE = { state: 'done', finished: '2026-11-23T10:00:00Z', report_available: true, folder_available: true,
  counts: { exported: 470, up_to_date: 7, failed: 3, skipped: 0 } };

test('a running Fusion export shows in one view what is known, and at its end what was saved', async () => {
  const { a, step, text, shown } = fusionPage();
  step({ state: 'running', version: '0.8.0', busy: null }, null, null);
  assert.ok(!shown('f-view') && shown('fusion-main'));
  step(fvBusy('job'), JOB, null);
  assert.ok(shown('f-view') && !shown('fusion-main'));
  assert.equal(a.active(), 'fv-headline');
  assert.equal(text('fv-headline'), 'Fusion is exporting');
  assert.equal(text('fv-count'), '120 of 480 items done');
  assert.equal(text('fv-doing'), 'Writing the STEP: 1 minute 5 seconds');
  assert.equal(text('fv-next'), 'Time left: about 2 h 05 min.');
  assert.ok(!shown('fv-back') && !shown('fv-report') && !shown('fv-hint') && !shown('fv-counts'));
  // The add-in's file is being rewritten: the page stays as it is.
  step({ state: 'running', version: null, busy: null }, JOB, null);
  assert.equal(text('fv-headline'), 'Fusion is exporting');
  step(fvBusy('job'), { ...JOB, failed: 3 }, null);
  assert.match(a.el('fv-history').children[0].children[1].textContent, /3 items could not be saved/);

  a.context.failures = { finished: DONE.finished, total: 3, items: [{ name: 'Clip', reason: 'No solid' }] };
  a.context.window.__TAURI__.core.invoke = async cmd => cmd === 'fusion_failures' ? a.context.failures : {};
  step({ state: 'running', version: '0.8.0', busy: null }, null, DONE);
  await new Promise(setImmediate);
  assert.equal(text('fv-headline'), 'The export finished with failures.');
  assert.ok(shown('fv-back') && shown('fv-report') && shown('fv-folder') && !shown('fv-right-now'));
  assert.deepEqual(a.el('fv-counts').children.map(row => row.children.map(part => part.textContent).join(' ')), ['Designs saved 477', 'Not saved 3']);
  assert.equal(a.el('fv-failures').children[0].children[1].textContent, 'Clip');
  assert.match(text('fv-failures-note'), /first 1 of 3/);
  // Nothing runs any more, and an end with failures gets no check mark.
  assert.ok(!shown('fv-foot'));
  assert.equal(a.el('fv-history').children[0].children[0].textContent, '!');
});

test('an export from the button in Fusion claims no counts, and an older result is not its end', () => {
  const { a, step, text, shown } = fusionPage();
  // A job file left by a crash says nothing about the button's export.
  step(fvBusy('button'), JOB, null);
  assert.ok(!shown('fv-count') && !shown('fv-bar') && !shown('fv-next') && shown('fv-hint'));
  assert.match(text('fv-note'), /not reported here/);
  assert.equal(text('fv-doing'), 'Exporting, seen here for 0 seconds');
  step({ state: 'running', version: '0.8.0', busy: null }, null, DONE);
  assert.equal(text('fv-headline'), 'Fusion is no longer exporting');
  assert.ok(!shown('fv-report') && !shown('fv-counts') && !shown('fv-failures'));
  step(fvBusy('button'), null, null);
  step({ state: 'not_running' }, null, null);
  assert.equal(text('fv-headline'), 'Fusion stopped answering');
  a.run("show('home')");
  assert.ok(!shown('f-view') && shown('fusion-main'));
});

// What a newer add-in reports about an export from the button, as the app's side passes it on.
const PRESSED = { done: 11, total: 40, failed: 0, started: '2026-11-23T09:12:40+00:00', updated: '2026-11-23T09:29:50+00:00',
  step: { step: 'f3d', started: FT / 1000 - 65, minutes_left: null }, minutes_left: 25 };
const pressed = (over = {}, busy = 'button') => ({ ...fvBusy(busy), progress: { ...PRESSED, ...over } });

test('an export from the button shows the counts, the step, and the time left that the add-in reports', () => {
  const { a, step, text, shown } = fusionPage();
  // A job file left by a crash does not get in the way.
  step(pressed(), JOB, null);
  assert.equal(text('fv-count'), '11 of 40 items done');
  assert.ok(shown('fv-bar') && !shown('fv-note') && !shown('fv-counts'));
  assert.equal(text('fv-doing'), 'Writing the .f3d: 1 minute 5 seconds');
  assert.equal(text('fv-next'), 'Time left: about 25 minutes.');
  assert.equal(text('fv-last'), 'Last news from Fusion: 10 seconds ago');
  // It can be stopped only in Fusion.
  assert.ok(!shown('fv-stop') && shown('fv-hint'));
  assert.match(text('fv-hint'), /Cancel in Fusion/);
  step(pressed({ failed: 2, step: null }), null, null);
  assert.deepEqual(a.el('fv-counts').children.map(row => row.children.map(part => part.textContent).join(' ')), ['Not saved 2']);
  assert.match(a.el('fv-history').children[0].children[1].textContent, /2 items could not be saved/);
  assert.equal(text('fv-doing'), 'Exporting for 17 minutes 20 seconds');
  assert.equal(text('fv-next'), 'Time left: about 25 minutes.');
  for (const [code, words] of [['listing', 'Listing the designs'], ['tool_libraries', 'Saving the tool libraries'], ['f3z', 'Building the .f3z files']]) {
    step(pressed({ step: { step: code, started: FT / 1000 - 5, minutes_left: null } }), null, null);
    assert.equal(text('fv-doing'), words + ': 5 seconds');
  }
});

test('an export from the button without a total has no bar, and without counts promises none', () => {
  const { step, text, shown } = fusionPage();
  step(pressed({ total: null, minutes_left: null }), null, null);
  assert.equal(text('fv-count'), '11 items done');
  assert.ok(!shown('fv-bar') && !shown('fv-next'));
  assert.equal(text('fv-note'), 'Fusion has not reported a total.');
  const nothing = Object.fromEntries(Object.keys(PRESSED).map(key => [key, null]));
  step(pressed(nothing), null, null);
  assert.ok(!shown('fv-count') && !shown('fv-last') && !shown('fv-counts'));
  assert.equal(text('fv-note'), 'No counts yet.');
});

test('old news of an export from the button says that Fusion may be busy', () => {
  const { step, text } = fusionPage();
  step(pressed(), null, null, FT + 289000);
  assert.doesNotMatch(text('fv-why'), /No news/);
  step(pressed(), null, null, FT + 290000);
  assert.match(text('fv-why'), /No news for a while\. Fusion may be busy with one large design\./);
  assert.equal(text('fv-last'), 'Last news from Fusion: 5 minutes ago');
});

test('the last counts of an export from the button are not shown as its result', () => {
  for (const [agent, headline] of [[{ state: 'running', version: '0.8.0', busy: null }, 'Fusion is no longer exporting'],
    [{ state: 'not_running' }, 'Fusion stopped answering']]) {
    const { step, text, shown } = fusionPage();
    step(pressed({ done: 40 }), null, null);
    // The result of a job that ended later belongs to that job.
    step(agent, null, DONE);
    assert.equal(text('fv-headline'), headline);
    assert.ok(!shown('fv-count') && !shown('fv-bar') && !shown('fv-counts') && !shown('fv-next') && !shown('fv-right-now') && !shown('fv-report'));
    assert.equal(text('fv-note'), 'Last news before the end: 40 of 40 items done. This is not the final count.');
  }
});

test('an export from the command line gets no Stop, and its counts do not stay for the next one', () => {
  const { a, step, text, shown } = fusionPage();
  a.run('fusionMine = { waiting: true, stopping: false }');
  step(pressed({}, 'job'), null, null);
  assert.equal(text('fv-count'), '11 of 40 items done');
  assert.ok(!shown('fv-stop') && !shown('fv-hint'));
  // It ends, and the export started here is next.
  step({ state: 'running', version: '0.8.0', busy: null }, null, null);
  assert.equal(text('fv-headline'), 'Waiting for Fusion to start the export');
  assert.ok(!shown('fv-count') && shown('fv-stop'));
});

// "Keep this backup up to date".
const NEXT = Date.UTC(2099, 11, 28, 12) / 1000;
const backupDay = seconds => new Date(seconds * 1000).toLocaleDateString('en-US', { weekday: 'long', month: 'long', day: 'numeric' });
const switchedOn = (over = {}) => ({ state: 'on', every: 'week', next: NEXT, last: { at: NEXT - 604800, outcome: 'done' }, output_dir: '/exports', folder_missing: false, folder_refused: false, covers_finished: false, ...over });
const allRequest = { links: [], outputDir: '/exports', step: true, drawings: true, slow: false, waitForAllowance: true, allDocuments: true };
async function withBackup(view = { state: 'off' }) {
  const calls = [];
  const box = { view };
  const a = app(async (cmd, args) => {
    calls.push([cmd, plain(args ?? {})]);
    if (cmd === 'backup_status') return box.view;
    if (cmd === 'backup_on') box.view = switchedOn({ covers_finished: true });
    if (cmd === 'backup_off') box.view = { state: 'off' };
    return cmd === 'onshape_unfinished' ? null : {};
  });
  a.run(fs.readFileSync(__dirname + '/backup.js', 'utf8'));
  await a.run('eventsReady');
  await new Promise(setImmediate);
  a.calls = name => calls.filter(c => c[0] === name).map(c => c[1]);
  a.box = box;
  return a;
}
const settle = async () => { for (let i = 0; i < 5; i++) await new Promise(setImmediate); };
async function exportedAll(a, state = 'done', request = allRequest) {
  await a.run('startOnshape(' + JSON.stringify(request) + ')');
  send(a, { type: 'started', documents: [] });
  send(a, { type: 'ended', state });
  await settle();
}

test('with no backup nothing about one is shown', async () => {
  const a = await withBackup();
  assert.equal(a.el('backup').hidden, true);
});

test('a finished export of all documents offers to keep it up to date', async () => {
  const a = await withBackup();
  await exportedAll(a);
  assert.equal(a.el('backup').hidden, false);
  assert.equal(a.el('backup-offer').hidden, false);
  a.el('backup-every').value = 'month';
  await a.el('backup-on').click();
  await settle();
  assert.deepEqual(a.calls('backup_on'), [{ every: 'month' }]);
  assert.equal(a.el('backup-offer').hidden, true);
  assert.equal(a.el('backup-on-state').hidden, false);
});

test('a stopped export and an export of links offer nothing', async () => {
  const stopped = await withBackup();
  await exportedAll(stopped, 'canceled');
  assert.equal(stopped.el('backup').hidden, true);
  const links = await withBackup();
  await exportedAll(links, 'done', linkRequest());
  assert.equal(links.el('backup').hidden, true);
});

test('not now closes the offer', async () => {
  const a = await withBackup();
  await exportedAll(a);
  a.el('backup-not-now').click();
  assert.equal(a.el('backup').hidden, true);
  assert.deepEqual(a.calls('backup_on'), []);
});

test('the page says when the next backup is and how the last one ended, and switches it off', async () => {
  const a = await withBackup(switchedOn());
  const text = () => a.el('backup-text').textContent;
  assert.equal(text(), 'All documents you own are backed up every week into /exports.\nNext backup: ' + backupDay(NEXT)
    + '.\nLast backup: ' + backupDay(NEXT - 604800) + '. It finished.');
  for (const [over, expected] of [
    [{ last: { at: 0, outcome: 'sign_in' } }, /waiting for you to sign in to Onshape\. Click Back up now\./],
    [{ last: { at: 0, outcome: 'running' } }, /It did not finish\./],
    [{ next: 1 }, /Next backup: as soon as nothing else is running\./],
    [{ folder_missing: true }, /That folder is not there now, or it is empty\./],
  ]) {
    a.box.view = switchedOn(over);
    await a.run('backupRefresh()');
    assert.match(text(), expected);
  }
  await a.el('backup-off').click();
  await settle();
  assert.equal(a.el('backup').hidden, true);
});

test('a backup set up in a folder of the app says that none starts, why, and what to do', async () => {
  const a = await withBackup(switchedOn({ folder_refused: true, last: { at: 0, outcome: 'failed' } }));
  assert.equal(a.el('backup-text').textContent, 'All documents you own are backed up every week into /exports.\n'
    + 'No new backup starts there, because uninstalling CAD Lifeboat can delete that folder. Export all your documents into another folder, then switch the backup on there.');
  // An export into another folder offers to keep that one up to date instead.
  await exportedAll(a, 'done', { ...allRequest, outputDir: '/elsewhere' });
  assert.equal(a.el('backup-offer').hidden, false);
});

test('damaged backup settings are said, and nothing is on', async () => {
  const a = await withBackup({ state: 'damaged' });
  assert.equal(a.el('backup').hidden, false);
  assert.equal(a.el('backup-damaged').hidden, false);
  assert.equal(a.el('backup-on-state').hidden, true);
});

test('a backup the app started is shown with its own choices, and is resumed by a click as usual', async () => {
  const a = await withBackup(switchedOn({ covers_finished: true }));
  send(a, { type: 'started', documents: [], request: { ...allRequest, slow: true, outputDir: '\\\\?\\D:\\Exports' } });
  await settle();
  assert.equal(a.run('lastRequest.outputDir'), 'D:\\Exports');
  assert.equal(a.run('lastRequest.slow'), true);
  assert.equal(a.el('backup-now').disabled, true);
  send(a, { type: 'ended', state: 'done' });
  await settle();
  assert.equal(a.el('backup-now').disabled, false);
  assert.equal(a.el('backup-offer').hidden, true);
  await a.el('backup-now').click();
  assert.equal(a.calls('backup_now').length, 1);
});

test('a quiet export goes on quietly after a restart, and Resume by a click does not', async () => {
  const saved = { ...allRequest, quiet: true };
  const calls = [];
  const a = app(async (cmd, args) => { calls.push([cmd, plain(args ?? {})]); return cmd === 'onshape_unfinished' ? saved : {}; });
  await settle();
  assert.equal(calls.find(c => c[0] === 'onshape_start')[1].quiet, true);
  send(a, { type: 'ended', state: 'failed', message: 'Please sign in to Onshape.' });
  assert.equal(a.run('lastRequest.quiet'), undefined);
});

test('a finished export offers the overview only when the page is there', async () => {
  for (const there of [true, false]) {
    const { a, calls, send, shown } = await running(async cmd => cmd === 'has_overview' ? there : {});
    send({ ...VIEW, state: 'finished', step: 'done', part: undefined });
    assert.ok(!shown('r-overview'));
    send({ type: 'ended', state: 'done' });
    await new Promise(setImmediate);
    assert.equal(!!shown('r-overview'), there);
    if (!there) continue;
    await a.el('r-overview').click();
    assert.deepEqual(plain(calls.find(c => c[0] === 'open_overview')[1]), { path: '/exports' });
  }
});

// The script of the overview page that the export writes, run on a small stand-in for a browser.
function overview(rows, note = '', others, unread) {
  const nodes = new Map();
  const node = tag => ({
    tag, children: [], attrs: {}, value: '', textContent: '', disabled: false,
    append(...more) { this.children.push(...more); },
    replaceChildren(...more) { this.children = more; },
    setAttribute(k, v) { this.attrs[k] = String(v); },
    addEventListener(type, fn) { this[type] = fn; },
  });
  const el = id => {
    if (!nodes.has(id)) nodes.set(id, node(id));
    return nodes.get(id);
  };
  el('data').textContent = JSON.stringify({ written: '2026-01-02T03:04:05Z', documents: 2, files: 1, bytes: 1500, note, rows, others, unread });
  vm.runInNewContext(fs.readFileSync(__dirname + '/../crates/onshape-export/src/summary_page.js', 'utf8'),
    { document: { getElementById: el, createElement: node }, Intl });
  const text = n => typeof n === 'string' ? n : n.textContent + n.children.map(text).join('');
  const all = (n, tag) => typeof n === 'string' ? [] : [...(n.tag === tag ? [n] : []), ...n.children.flatMap(c => all(c, tag))];
  const shownRows = () => el('rows').children;
  return { el, shownRows, text, all, documents: () => shownRows().map(row => text(row.children[0])) };
}
const pageRow = (d, t, more = {}) => ({ d, t, k: 'part_studio', s: 'complete', r: null, b: 0, m: '', f: [], ...more });

test('the overview page shows names as text and links only to files beside it', () => {
  const page = overview([pageRow('</script><b>x</b>', 'javascript:alert(1)\u202e"', {
    b: 1500,
    f: [{ h: './a%20b.step', n: 'a b.step', old: false }, { h: 'javascript:alert(1)', n: 'javascript:alert(1)', old: true }],
  })]);
  const [row] = page.shownRows();
  assert.equal(page.text(row.children[0]), '</script><b>x</b>');
  assert.equal(row.children[0].children[0].tag, 'bdi');
  assert.deepEqual(page.all(row, 'a').map(a => a.attrs.href), ['./a%20b.step']);
  assert.match(page.text(row.children[6]), /javascript:alert\(1\) \(earlier version\)/);
  assert.equal(page.text(row.children[4]), '1.5 KB');
  assert.match(page.el('totals').textContent, /2 documents, 1 file, 1.5 KB/);
});

test('the overview page names other documents as text and links only to Onshape', () => {
  const address = 'https://cad.onshape.com/documents/0123456789abcdef01234567/m/r/e/gear';
  const file = { h: './Top.step', n: 'Top.step', old: false };
  const page = overview([pageRow('Doc', 'Top')], '', [
    { n: '<img src=x>', o: true, a: false, u: [address], d: [{ d: '<b>Doc</b>', t: 'Top', f: [file] }] },
    { n: '', o: false, a: true, u: ['javascript:alert(1)', 'https://example.com/documents/x', 'https://onshape.com.example.com/documents/x'], d: [{ d: '', t: 'Top', f: [] }, { d: 'Doc', t: 'Other', f: [] }] },
  ]);
  const section = page.el('others');
  const text = page.text(section);
  assert.equal(page.all(section, 'h2')[0].textContent, 'Parts from other documents');
  assert.match(text, /The STEP file of an assembly already has the shape of these parts\. Only their own history is missing\./);
  assert.match(text, /<img src=x>\. This backup has it only in part or at another revision/);
  assert.match(text, /A document that isn’t in this backup\. Onshape didn’t let your account save it/);
  assert.match(text, /Used by 1 design/);
  assert.match(text, /Used by 2 designs/);
  assert.deepEqual(page.all(section, 'a').map(a => a.attrs.href), [address, './Top.step']);
  assert.equal(page.all(section, 'img').length, 0);
  assert.equal(overview([pageRow('Doc', 'Top')]).el('others').children.length, 0);
  // A note about configurations does not take the place of these.
  const both = overview([pageRow('Doc', 'Top')], '1 tab has more.', [{ n: 'Gears', o: false, a: false, u: [address], d: [] }]);
  assert.equal(both.el('note').textContent, '1 tab has more.');
  assert.match(both.text(both.el('others')), /Gears/);
  // Designs that say nothing yet are named too, also when no other document is known.
  const unread = overview([pageRow('Doc', 'Top')], '', undefined, 2);
  assert.match(unread.text(unread.el('others')), /2 designs could not be checked for parts from other documents: no history or list of parts is saved, or it can’t be read\./);
});

test('the overview page says which tabs lack configurations, and how many in all', () => {
  const r = 'Onshape has 8 configurations of it, and only the default one is saved.';
  const page = overview([pageRow('Doc', 'One', { s: 'configurations', r }), pageRow('Doc', 'Two')], '1 tab has more.');
  assert.equal(page.el('note').textContent, '1 tab has more.');
  assert.equal(page.el('note').hidden, false);
  assert.equal(page.text(page.shownRows()[0].children[3]), 'Not every configuration: ' + r);
  page.el('filter').value = 'configurations';
  page.el('filter').change();
  assert.equal(page.shownRows().length, 1);
  assert.equal(overview([pageRow('Doc', 'Two')]).el('note').hidden, true);
});

test('the overview page searches, filters, sorts, and pages through many rows', () => {
  const rows = Array.from({ length: 20000 }, (_, n) => pageRow('Doc ' + n, 'Tab', n === 7 ? { s: 'failed', r: 'Refused.' } : {}));
  const page = overview(rows);
  assert.equal(page.shownRows().length, 200);
  assert.equal(page.el('previous').disabled, true);
  assert.deepEqual(page.documents().slice(0, 3), ['Doc 0', 'Doc 1', 'Doc 2']);
  page.el('next').click();
  assert.equal(page.documents()[0], 'Doc 200');
  page.el('columns').children[0].children[0].click();
  assert.equal(page.documents()[0], 'Doc 19999');
  assert.equal(page.el('columns').children[0].attrs['aria-sort'], 'descending');
  page.el('search').value = 'doc 1999 tab';
  page.el('search').input();
  assert.equal(page.shownRows().length, 12); // 1999, 11999, and 19990 to 19999
  page.el('search').value = '';
  page.el('filter').value = 'failed';
  page.el('filter').change();
  assert.deepEqual(page.documents(), ['Doc 7']);
  assert.match(page.text(page.shownRows()[0].children[3]), /Failed: Refused\./);
});

test('company documents and another address are chosen only with all documents', async () => {
  const requests = [];
  const storage = new Map();
  const a = app(async (cmd, args) => { if (cmd === 'onshape_start') requests.push(plain(args)); return {}; }, undefined, undefined, storage);
  a.el('o-all').checked = false; // For links, a first-time user unchecks this.
  a.el('o-all').change();
  assert.match(html, /id="o-company" type="checkbox"[^>]*> Also documents my company or school owns/);
  assert.match(html, /id="o-company-hint" class="hint">Ask first whether you may keep copies\./);
  assert.doesNotMatch(html, /id="o-company"[^>]*checked/);
  const submit = async () => {
    a.el('o-form').submit({ preventDefault() {} });
    await a.run('eventsReady');
    await new Promise(setImmediate);
    a.run("handleEvent({type:'ended', state:'done'})");
  };
  await a.run('eventsReady');
  a.el('o-folder').value = '/exports';
  for (const id of ['o-step', 'o-drawings', 'o-wait']) a.el(id).checked = true;
  a.el('o-company').checked = true;
  a.el('o-address').value = ' acme.onshape.com ';
  a.el('o-links').value = 'x';
  await submit();
  assert.equal('companyDocuments' in requests[0] || 'address' in requests[0], false);
  a.el('o-all').checked = true;
  a.el('o-all').change();
  assert.equal(a.el('o-company-field').hidden, false);
  await submit();
  assert.equal(requests[1].companyDocuments, true);
  assert.equal(requests[1].address, 'acme.onshape.com');
  const kept = plain(a.run('checkedRequest(lastRequest)'));
  assert.equal(kept.companyDocuments, true);
  assert.equal(kept.address, 'acme.onshape.com');
});

test('documents my designs use are saved with links and with all documents, and the choice is kept', async () => {
  const requests = [];
  const a = app(async (cmd, args) => { if (cmd === 'onshape_start') requests.push(plain(args)); return {}; });
  assert.match(html, /id="o-linked" type="checkbox"[^>]*> Also save documents my designs use/);
  assert.doesNotMatch(html, /id="o-linked"[^>]*checked/);
  const submit = async () => {
    a.el('o-form').submit({ preventDefault() {} });
    await a.run('eventsReady');
    await new Promise(setImmediate);
    a.run("handleEvent({type:'ended', state:'done'})");
  };
  await a.run('eventsReady');
  a.el('o-folder').value = '/exports';
  for (const id of ['o-step', 'o-drawings', 'o-wait']) a.el(id).checked = true;
  a.el('o-links').value = 'x';
  a.el('o-all').checked = false;
  a.el('o-all').change();
  a.el('o-linked').checked = true;
  await submit();
  assert.deepEqual([requests[0].links, requests[0].linkedDocuments], [['x'], true]);
  assert.equal(plain(a.run('checkedRequest(lastRequest)')).linkedDocuments, true);
  a.el('o-all').checked = true;
  a.el('o-all').change();
  await submit();
  assert.equal(requests[1].linkedDocuments, true);
  assert.equal(plain(a.run('checkedRequest(lastRequest)')).linkedDocuments, true);
  a.el('o-linked').checked = false;
  await submit();
  assert.equal('linkedDocuments' in requests[2], false);
});

test('Resume after a reload keeps the choice of documents my designs use', async () => {
  for (const [linked_documents, all_documents] of [[true, true], [true, false], [false, true], [undefined, true]]) {
    const history = {
      request: { documents: all_documents ? [] : ['x'], output_dir: '/out', step: true, drawings: true, slow: false, wait_for_allowance: true, all_documents, linked_documents },
      events: [{ sequence: 1, output_dir: '/out', event: { type: 'started' } }],
    };
    const calls = [];
    const a = app(async (cmd, args) => { calls.push([cmd, plain(args ?? {})]); return cmd === 'onshape_history' ? history : {}; }, undefined, history);
    await a.run('eventsReady');
    a.run("handleEvent({type:'ended', state:'canceled'})");
    a.el('o-resume').click();
    await new Promise(setImmediate);
    const start = calls.find(c => c[0] === 'onshape_start')[1];
    assert.equal(start.linkedDocuments, linked_documents ? true : undefined);
  }
});

test('the count says own and company documents apart, and names the address', () => {
  const a = app();
  const text = ev => a.run('listedText(' + JSON.stringify({ not_owned: 0, trashed: 0, folders_not_opened: 0, ...ev }) + ')');
  assert.equal(text({ documents: 2 }), 'You own 2 documents on cad.onshape.com.');
  assert.equal(text({ documents: 4, company: 3, host: 'acme.onshape.com' }),
    'You own 1 document on acme.onshape.com. Your company or school owns 3 more that you can open.');
  assert.equal(text({ documents: 0, company: 0 }), 'No documents were found on cad.onshape.com.');
});

test('Choose documents lists with the company choice and the address of the export', async () => {
  const p = picker(async () => ({ folders_not_opened: 0, documents: [] }));
  p.a.el('o-company').checked = true;
  p.a.el('o-address').value = ' acme.onshape.com ';
  await p.a.el('o-pick').click();
  assert.deepEqual(p.calls.find(c => c[0] === 'onshape_list_documents')[1],
    { outputDir: '/out', slow: false, companyDocuments: true, address: 'acme.onshape.com' });
  assert.match(p.a.el('o-docs-status').textContent, /No documents were found on acme\.onshape\.com\./);
});

test('a backup of chosen documents does not say all documents', async () => {
  const a = await withBackup(switchedOn({ some_left_out: true }));
  assert.match(a.el('backup-text').textContent, /^The documents you chose are backed up every week into \/exports\./);
});

test('the start of an export shows few choices, and the rest is under More options, closed', () => {
  const form = html.slice(html.indexOf('<div id="o-band"'), html.indexOf('</form>'));
  const from = text => form.indexOf(text);
  const [start, card] = [from('<details id="o-more"'), from('<div id="o-files-card"')];
  assert.match(form.slice(start), /^<details id="o-more" class="more">\s*<summary>More options</);
  assert.equal(html.match(/<details id="o-more"[^>]*\bopen\b/), null);
  const ids = text => [...text.matchAll(/<(?:input|select|textarea|button)\b[^>]*?\bid="([^"]+)"/g)].map(m => m[1]);
  assert.deepEqual(ids(form.slice(0, start)), ['o-start', 'o-choose', 'o-folder', 'o-all', 'o-pick', 'o-links', 'o-one-tab']);
  assert.deepEqual(ids(form.slice(start, card)), ['o-company', 'o-address', 'o-workspaces', 'o-linked', 'o-versions']);
  // The other cards stand beside the first one only while More options is open.
  const css = fs.readFileSync(__dirname + '/style.css', 'utf8');
  assert.match(css, /#page:not\(\.options-open\) \.o-card \{ display: none; \}/);
  // Nested rules need a newer macOS than the app asks for.
  const flat = css.replace(/\/\*[\s\S]*?\*\//g, '').replace(/@keyframes[^{]*\{(?:[^{}]*\{[^{}]*\})*\s*\}/g, '')
    .replace(/@media[^{]*\{((?:[^{}]*\{[^{}]*\})*)\s*\}/g, '$1');
  assert.equal(flat.match(/\{[^{}]*\{/), null);
  assert.equal(form.match(/<div id="o-(?:files|pace)-card" class="[^"]*\bo-card\b/g).length, 2);
  assert.deepEqual(ids(form.slice(card)), ['o-step', 'o-shape-formats', 'o-configurations', 'o-drawings', 'o-drawing-formats', 'o-folders', 'o-pace', 'o-wait', 'o-sign-in']);
});

test('the start page has a band and three cards with plain headings, and no hint is longer than two sentences', () => {
  const start = html.slice(html.indexOf('<div id="o-band"'), html.indexOf('</form>'));
  assert.deepEqual([...start.matchAll(/<h3 id="[^"]+">([^<]+)<\/h3>/g)].map(m => m[1]),
    ['Save documents by link', 'Where and which documents', 'Which files', 'Folders and pace']);
  // The band with Start comes first.
  assert.ok(start.indexOf('id="o-start"') < start.indexOf('id="o-first-title"'));
  // The limit on conversions is said once for all formats.
  assert.equal(start.match(/one more conversion/g).length, 1);
  const hints = [...start.matchAll(/<(p|span)\b[^>]*class="hint"[^>]*>([^<]*)<\/\1>/g)].map(m => m[2]);
  assert.ok(hints.length >= 12);
  for (const hint of hints) {
    assert.match(hint, /\.$/, hint);
    const ends = hint.replace(/\.x_t|\w+\.onshape\.com(?!\.$)/g, '').match(/[.!?](\s|$)/g);
    assert.ok(ends.length <= 2 && !hint.includes(';'), hint);
    assert.doesNotMatch(hint, /allowance|daily|translation|\bkinds?\b|tabs with a revision/, hint);
  }
});

// The page as it opens: the fake elements do not read the HTML.
function startForm(invoke, storage) {
  const a = app(invoke, undefined, undefined, storage);
  for (const id of ['o-step', 'o-drawings', 'o-wait', 'o-folders']) a.el(id).checked = true;
  const changed = () => { a.el('o-more').change(); return a.el('o-more-changed').textContent; };
  return { a, changed };
}

test('the closed More options names what differs from the default', () => {
  const { a, changed } = startForm();
  assert.equal(changed(), '');
  a.el('o-versions').value = 'all';
  assert.equal(changed(), ': 1 changed (named versions)');
  a.el('o-pace').value = 'slow';
  a.el('o-wait').checked = false;
  a.el('o-folders').checked = false;
  a.el('o-drawing-formats').value = 'pdf,dwg,dxf';
  a.el('o-shape-formats').value = 'step,parasolid';
  a.el('o-configurations').checked = true;
  assert.equal(changed(), ': 7 changed (named versions, Parasolid, configurations, DWG and DXF, folders off, slower speed, no carrying on)');
  // What does not apply is not counted.
  a.el('o-step').checked = false;
  a.el('o-drawings').checked = false;
  assert.equal(changed(), ': 6 changed (named versions, no STEP, no drawings, folders off, slower speed, no carrying on)');
  // The count is part of the summary's name, so it is not announced a second time.
  assert.match(html, /<summary>More options<span id="o-more-changed" class="changed"><\/span><\/summary>/);
});

test('options of all documents count only with all documents, and keep their values', () => {
  const { a, changed } = startForm();
  a.el('o-all').checked = false; // For links, a first-time user unchecks this.
  a.el('o-all').change();
  a.el('o-company').checked = true;
  a.el('o-address').value = ' name.onshape.com ';
  a.el('o-workspaces').checked = true;
  assert.equal(changed(), '');
  a.el('o-all').checked = true;
  a.el('o-all').change();
  assert.equal(a.el('o-more-changed').textContent, ': 3 changed (company documents, Onshape address, other workspaces)');
  a.el('o-all').checked = false;
  a.el('o-all').change();
  assert.equal(a.el('o-more-changed').textContent, '');
  assert.equal(a.el('o-workspaces').checked, true);
});

test('an option that does not apply is hidden, not greyed out, and keeps its value', () => {
  const { a, changed } = startForm();
  a.el('o-shape-formats').value = 'step,parasolid';
  a.el('o-drawing-formats').value = 'pdf,dxf';
  a.el('o-configurations').checked = true;
  for (const on of [false, true]) {
    a.el('o-step').checked = on;
    a.el('o-drawings').checked = on;
    changed();
    assert.equal(a.el('o-step-field').hidden, !on);
    for (const id of ['o-shape-formats', 'o-drawing-formats']) assert.equal(a.el(id).hidden, !on);
    assert.equal(a.el('o-step-name').textContent, on ? 'Shapes as' : 'Shapes as STEP files');
    assert.equal(a.el('o-drawings-name').textContent, on ? 'Drawings as' : 'Drawings as PDF files');
    for (const id of ['o-shape-formats', 'o-drawing-formats', 'o-configurations']) assert.equal(a.el(id).disabled, false);
  }
  assert.equal(a.el('o-shape-formats').value, 'step,parasolid');
  assert.equal(a.el('o-drawing-formats').value, 'pdf,dxf');
  assert.equal(a.el('o-configurations').checked, true);
});

test('folders count as changed only when they differ from what the output folder has', async () => {
  const { a, changed } = startForm(async cmd => cmd === 'onshape_folders' ? false : {});
  a.el('o-folder').value = '/old';
  await a.run('showFolders()');
  assert.equal(changed(), '');
  a.el('o-folders').checked = true;
  a.el('o-folders').change();
  assert.equal(changed(), ': 1 changed (folders on)');
});

test('the form shows and counts every choice of a resumed export, and a remembered speed', async () => {
  const unfinished = { links: [], outputDir: '/out', step: false, drawings: false, slow: true, waitForAllowance: false, allDocuments: true, allWorkspaces: true, versions: '3' };
  const { a } = startForm(async cmd => cmd === 'onshape_unfinished' ? unfinished : {});
  await a.run('eventsReady');
  await new Promise(setImmediate);
  for (const id of ['o-step', 'o-drawings', 'o-wait']) assert.equal(a.el(id).checked, false, id);
  assert.equal(a.el('o-more-changed').textContent, ': 6 changed (other workspaces, named versions, no STEP, no drawings, slower speed, no carrying on)');

  const { changed } = startForm(undefined, new Map([['onshape-pace', 'slow']]));
  assert.equal(changed(), ': 1 changed (slower speed)');
});

// Start and Stop on the Fusion page. `fake` is what the app's side answers, changed by a test.
async function startPage(over = {}, storage = new Map([['fusion-folder', '/exports']])) {
  const fake = {
    status: fusionStatus({ installed: { version: '1.2.0' }, plan: { action: 'up_to_date' }, agent: { state: 'running', version: '1.2.0', busy: null } }),
    agent: { state: 'running', version: '1.2.0', busy: null }, current: null, job: null, result: null,
    refuse: null, withdrawn: false, calls: [], ...over,
  };
  const a = app(async (cmd, args) => {
    fake.calls.push([cmd, args]);
    if (cmd === 'fusion_status') return fake.status;
    if (cmd === 'fusion_agent') return fake.agent;
    if (cmd === 'fusion_export_current') return fake.current;
    if (cmd === 'fusion_job_progress') return fake.job;
    if (cmd === 'fusion_result') return fake.result;
    if (cmd === 'fusion_export_start') {
      if (fake.refuse) throw fake.refuse;
      fake.current = { waiting: true, stopping: false };
    }
    if (cmd === 'fusion_export_stop') return { withdrawn: fake.withdrawn };
    if (cmd === 'choose_folder') return '/elsewhere';
    if (cmd === 'save_folder_problem') return fake.problem;
    return {};
  }, undefined, undefined, storage);
  // The test page starts with every part shown.
  a.el('f-view').hidden = true;
  a.run("show('fusion')");
  await new Promise(setImmediate);
  return { a, fake, storage, poll: () => a.run('pollFusion()'), sent: name => fake.calls.filter(call => call[0] === name) };
}
const mineRunning = { waiting: false, stopping: false };
const busyWithJob = { state: 'running', version: '1.2.0', busy: 'job' };
const progress = mine => ({ done: 2, total: 5, failed: 0, mine, updated: new Date().toISOString(), started: new Date().toISOString(), step: null });

test('Start export sends the remembered folder and the wide view follows the export to its failures', async () => {
  const { a, fake, poll, sent } = await startPage();
  assert.equal(a.el('f-export').hidden, false);
  assert.equal(a.el('f-folder').value, '/exports');
  assert.match(html, /cannot use Fusion while it exports, and Fusion must stay signed in/);
  await a.el('f-start').click();
  assert.deepEqual(plain(sent('fusion_export_start')), [['fusion_export_start', { outputDir: '/exports' }]]);
  assert.equal(a.el('f-view').hidden, false);
  assert.equal(a.el('fv-headline').textContent, 'Waiting for Fusion to start the export');
  assert.equal(a.el('fv-stop').textContent, 'Cancel the export');
  Object.assign(fake, { agent: busyWithJob, current: mineRunning, job: progress(true) });
  await poll();
  assert.equal(a.el('fv-headline').textContent, 'Fusion is exporting');
  assert.match(a.el('fv-why').textContent, /You started this export here/);
  assert.equal(a.el('fv-stop').hidden, false);
  assert.equal(a.el('fv-stop').textContent, 'Stop after this design');
  assert.equal(a.el('fv-count').textContent, '2 of 5 items done');
  assert.match(a.el('fv-foot-text').textContent, /close CAD Lifeboat/);
  Object.assign(fake, { agent: { state: 'running', version: '1.2.0', busy: null }, current: null, job: null,
    result: { state: 'done', finished: new Date(Date.now() + 1000).toISOString(), counts: { failed: 1 }, report_available: true } });
  await poll();
  assert.equal(a.el('fv-headline').textContent, 'The export finished with failures.');
  assert.equal(a.el('fv-stop').hidden, true);
  assert.equal(a.el('fv-report').hidden, false);
});

test('an export that fails before any progress still shows why', async () => {
  const { a, fake, poll } = await startPage();
  await a.el('f-start').click();
  Object.assign(fake, { current: null, result: { state: 'failed', reason: 'folder_busy', finished: new Date().toISOString() } });
  await poll();
  assert.equal(a.el('fv-headline').textContent, 'Another export is using the output folder.');
});

const OWN_FOLDER = 'CAD Lifeboat keeps its own settings in this folder, and uninstalling can delete it. Choose another folder.';
test('the Fusion page refuses a folder of the app when it is chosen and when the export starts', async () => {
  const { a, fake, storage, sent } = await startPage({ problem: OWN_FOLDER, refuse: OWN_FOLDER });
  await a.el('f-choose').click();
  assert.deepEqual(plain(sent('save_folder_problem')), [['save_folder_problem', { path: '/elsewhere' }]]);
  // The message is about the folder that is shown, and the last good one is still remembered.
  assert.equal(a.el('f-folder-full').textContent, '/elsewhere');
  assert.equal(a.el('f-folder-message').textContent, OWN_FOLDER);
  assert.equal(a.el('f-folder-message').hidden, false);
  assert.equal(storage.get('fusion-folder'), '/exports');
  fake.problem = null;
  await a.el('f-choose').click();
  assert.equal(a.el('f-folder-message').hidden, true);
  assert.equal(storage.get('fusion-folder'), '/elsewhere');
  // A folder from saved settings is refused by the start.
  await a.el('f-start').click();
  assert.equal(a.el('f-folder-message').textContent, OWN_FOLDER);
  assert.equal(a.el('f-folder-message').hidden, false);
  assert.equal(a.el('f-view').hidden, true);
  assert.equal(a.active(), 'f-choose');
});
test('the Onshape page refuses a folder of the app when it is chosen and when the export starts', async () => {
  const storage = new Map([['onshape-folder', '/exports']]);
  const asked = [];
  let problem = OWN_FOLDER;
  const a = app(async (cmd, args) => {
    if (cmd === 'onshape_available') return true;
    if (cmd === 'choose_folder') return '/elsewhere';
    if (cmd === 'save_folder_problem') { asked.push(plain(args)); return problem; }
    if (cmd === 'onshape_start') throw OWN_FOLDER;
    return {};
  }, undefined, undefined, storage);
  await a.run('eventsReady');
  a.run("show('onshape')");
  await a.run('onshapeOpen()');
  await a.el('o-choose').click();
  assert.deepEqual(asked, [{ path: '/elsewhere' }]);
  assert.equal(a.el('o-folder-full').textContent, '/elsewhere');
  assert.equal(a.el('o-folder-message').textContent, OWN_FOLDER);
  assert.equal(a.el('o-folder-message').hidden, false);
  assert.equal(storage.get('onshape-folder'), '/exports');
  problem = null;
  await a.el('o-choose').click();
  assert.equal(a.el('o-folder-message').hidden, true);
  assert.equal(storage.get('onshape-folder'), '/elsewhere');
  await a.run('startOnshape(formRequest(true))');
  assert.equal(a.el('o-folder-message').textContent, OWN_FOLDER);
  assert.equal(a.el('o-folder-message').hidden, false);
  assert.equal(a.active(), 'o-choose');
});
test('an unfinished export into a folder of the app offers to choose another one', async () => {
  const storage = new Map([[UNFINISHED, record()]]);
  const into = [];
  const a = await reopened(storage, async (cmd, args) => {
    if (cmd === 'choose_folder') return '/elsewhere';
    if (cmd === 'onshape_start') { into.push(args.outputDir); if (args.outputDir !== '/elsewhere') throw OWN_FOLDER; }
    return {};
  });
  await a.el('unfinished-resume').click();
  assert.equal(a.el('unfinished-message').textContent, 'Error: ' + OWN_FOLDER);
  assert.equal(a.el('unfinished-choose').hidden, false);
  await a.el('unfinished-choose').click();
  assert.deepEqual(into, ['/exports', '/elsewhere']);
});
test('a check of the folder that fails, or answers for an earlier choice, refuses nothing', async () => {
  for (const page of ['o', 'f']) {
    const storage = new Map();
    const answers = [];
    let chosen = '/first';
    const a = app(async cmd => {
      if (cmd === 'choose_folder') return chosen;
      if (cmd === 'save_folder_problem') return new Promise((yes, no) => answers.push({ yes, no }));
      return {};
    }, undefined, undefined, storage);
    await a.run('eventsReady');
    const first = a.el(page + '-choose').click();
    await new Promise(setImmediate);
    chosen = '/second';
    const second = a.el(page + '-choose').click();
    await new Promise(setImmediate);
    assert.equal(answers.length, 2);
    answers[1].no(Error('no answer'));
    await second;
    answers[0].yes(OWN_FOLDER);
    await first;
    assert.equal(a.el(page + '-folder-full').textContent, '/second');
    assert.equal(a.el(page + '-folder-message').hidden, true);
    assert.equal(storage.get(page === 'o' ? 'onshape-folder' : 'fusion-folder'), '/second');
  }
});
test('Check a saved backup reads any folder, also one of the app, and does not ask whether it can save there', async () => {
  const { calls } = await checked(found());
  assert.equal(calls.filter(([cmd]) => cmd === 'onshape_check').length, 1);
  assert.equal(calls.some(([cmd]) => cmd === 'save_folder_problem'), false);
});

test('a refused start says what to do, and no folder starts nothing', async () => {
  const refused = 'Update the add-in with the button on this page, quit Fusion and open it again, then click Start export.';
  let page = await startPage({ refuse: refused });
  await page.a.el('f-start').click();
  assert.equal(page.a.el('f-export-message').textContent, 'Error: ' + refused);
  assert.equal(page.a.el('f-view').hidden, true);
  assert.equal(page.a.el('f-start').disabled, false);
  page = await startPage({}, new Map());
  await page.a.el('f-start').click();
  assert.match(page.a.el('f-export-message').textContent, /Choose where to save/);
  assert.equal(page.sent('fusion_export_start').length, 0);
  await page.a.el('f-choose').click();
  assert.equal(page.a.el('f-folder').value, '/elsewhere');
  assert.equal(page.storage.get('fusion-folder'), '/elsewhere');
});

test('after a restart the page finds its export again, and Stop stops after this design', async () => {
  const { a, fake, poll, sent } = await startPage({ agent: busyWithJob, current: mineRunning, job: progress(true),
    status: fusionStatus({ installed: { version: '1.2.0' }, plan: { action: 'up_to_date' }, agent: busyWithJob }) });
  assert.equal(a.el('f-view').hidden, false);
  assert.equal(a.el('fv-stop').hidden, false);
  await a.el('fv-stop').click();
  assert.equal(sent('fusion_export_stop').length, 1);
  assert.equal(a.el('fv-stop').disabled, true);
  assert.match(a.el('fv-why').textContent, /Stopping after this design/);
  fake.current = { waiting: false, stopping: true };
  await poll();
  assert.equal(a.el('fv-stop').disabled, true);
});

test('canceling before Fusion takes the export goes back to setup', async () => {
  const { a } = await startPage({ withdrawn: true });
  await a.el('f-start').click();
  await a.el('fv-stop').click();
  assert.equal(a.el('f-view').hidden, true);
  assert.equal(a.el('fusion-main').hidden, false);
  assert.equal(a.el('f-export-message').textContent, 'The export was not started.');
});

test('exports of another program and of the button in Fusion get no Stop', async () => {
  for (const [busy, job] of [['job', progress(false)], ['button', null]]) {
    const agent = { state: 'running', version: '1.2.0', busy };
    // Even with an export of our own still waiting behind it.
    const current = { waiting: true, stopping: false };
    const { a } = await startPage({ agent, current, job,
      status: fusionStatus({ installed: { version: '1.2.0' }, plan: { action: 'up_to_date' }, agent }) });
    assert.equal(a.el('fv-headline').textContent, 'Fusion is exporting');
    assert.equal(a.el('fv-stop').hidden, true, busy);
    assert.doesNotMatch(a.el('fv-foot-text').textContent, /close CAD Lifeboat/);
  }
});

// "Keep this backup up to date" for Fusion. `box.view` is what the app's side says, changed by a test.
const fusionOn = (over = {}) => ({ state: 'on', phase: 'not_due', every: 'week', start_by_itself: false, next: NEXT, later: null, starts: null,
  last: { at: NEXT - 604800, outcome: 'done', reason: null }, output_dir: '/exports', offer: null, ...over });
const fusionOff = (over = {}) => ({ ...fusionOn(), state: 'off', phase: null, every: null, next: null, last: null, output_dir: null, ...over });
async function withFusionBackup(view, storage = new Map()) {
  const calls = [], heard = {};
  const box = { view, refuse: null };
  const a = app(async (cmd, args) => {
    calls.push([cmd, plain(args ?? {})]);
    if (cmd === 'fusion_backup_status') return box.view;
    if (cmd.startsWith('fusion_backup_') && box.refuse) throw box.refuse;
    if (cmd === 'fusion_backup_on') box.view = fusionOn();
    if (cmd === 'fusion_backup_off') box.view = fusionOff({ offer: 'job-1' });
    if (cmd === 'fusion_backup_answer') box.view = fusionOn({ phase: { start: 'running', hour: 'later', skip: 'not_due' }[args.answer], later: NEXT });
    if (cmd === 'fusion_status') return fusionStatus({ installed: { version: '1.2.0' }, plan: { action: 'up_to_date' }, agent: { state: 'running', version: '1.2.0', busy: null } });
    if (cmd === 'fusion_agent') return { state: 'running', version: '1.2.0', busy: null };
    return cmd.startsWith('fusion_') ? null : {};
  }, async (name, fn) => { heard[name] = fn; return () => {}; }, undefined, storage);
  a.el('f-view').hidden = true;
  a.run(fs.readFileSync(__dirname + '/backup.js', 'utf8'));
  a.run(fs.readFileSync(__dirname + '/fusion-backup.js', 'utf8'));
  await settle();
  return { a, box, storage, heard, sent: name => calls.filter(c => c[0] === name).map(c => c[1]), shown: id => !a.el(id).hidden, text: id => a.el(id).textContent };
}

test('the Fusion backup is offered on the Fusion page only, and switched on with both choices', async () => {
  assert.match(html, /<input id="fb-by-itself" type="checkbox" aria-describedby="fb-by-itself-hint"> Start by itself/);
  const { a, sent, shown } = await withFusionBackup(fusionOff({ offer: 'job-1' }));
  assert.equal(shown('fusion-backup'), false);
  a.run("show('fusion')");
  await settle();
  assert.equal(shown('fb-offer'), true);
  assert.equal(a.el('fb-by-itself').checked, false);
  a.el('fb-every').value = 'month';
  a.el('fb-by-itself').checked = true;
  await a.el('fb-on').click();
  assert.deepEqual(sent('fusion_backup_on'), [{ every: 'month', startByItself: true }]);
  assert.equal(shown('fb-offer'), false);
  assert.equal(shown('fb-on-state'), true);
  assert.equal(a.active(), 'fb-now');
});

test('Not now is remembered for that Fusion export, and Switch off asks nothing again', async () => {
  const storage = new Map();
  const { a, box, shown } = await withFusionBackup(fusionOff({ offer: 'job-1' }), storage);
  a.run("show('fusion')");
  await settle();
  a.el('fb-not-now').click();
  assert.equal(shown('fusion-backup'), false);
  assert.equal(storage.get('fusion-backup-declined'), 'job-1');
  box.view = fusionOff({ offer: 'job-2' });
  await a.run('fusionBackupRefresh()');
  assert.equal(shown('fb-offer'), true);
  const on = await withFusionBackup(fusionOn());
  on.a.run("show('fusion')");
  await settle();
  await on.a.el('fb-off').click();
  assert.equal(on.sent('fusion_backup_off').length, 1);
  assert.equal(on.shown('fusion-backup'), false);
});

test('the message counts the minutes, and a screen reader hears it once', async () => {
  const starts = Math.floor(Date.now() / 1000) + 600;
  const { a, box, shown, text } = await withFusionBackup(fusionOn({ phase: 'asking', start_by_itself: true, starts }));
  assert.equal(shown('fb-ask'), true);
  assert.equal(shown('fb-now'), false);
  assert.equal(text('fb-ask-text'), 'The Fusion backup starts in 10 minutes. Fusion can’t be used while it runs.');
  const said = text('fb-ask-said');
  assert.match(said, /^The Fusion backup starts at .+\. Fusion can’t be used while it runs\.$/);
  a.run('renderFusionAsk(' + (starts * 1000 - 61000) + ')');
  assert.match(text('fb-ask-text'), /in 2 minutes\./);
  a.run('renderFusionAsk(' + (starts * 1000 + 5000) + ')');
  assert.match(text('fb-ask-text'), /in 1 minute\./);
  assert.equal(text('fb-ask-said'), said);
  assert.match(html, /<p id="fb-ask-text" aria-live="off"/);
  assert.match(html, /<p id="fb-ask-said" class="unseen" role="status"/);
  // Without the checkbox, no time is promised.
  box.view = fusionOn({ phase: 'asking' });
  await a.run('fusionBackupRefresh()');
  assert.equal(text('fb-ask-text'), 'The Fusion backup is ready to start. Fusion can’t be used while it runs.');
});

test('every answer to the message is passed on, and the focus stays on the page', async () => {
  for (const [button, answer, focus] of [['fb-start', 'start', 'fusionh1, h2'], ['fb-later', 'hour', 'fb-now'], ['fb-skip', 'skip', 'fb-now']]) {
    const { a, sent, shown } = await withFusionBackup(fusionOn({ phase: 'asking' }));
    await a.el(button).click();
    assert.deepEqual(sent('fusion_backup_answer'), [{ answer }]);
    assert.equal(shown('fb-ask'), false, button);
    assert.equal(a.active(), focus, button);
    assert.equal(a.el('fusion').hidden, answer !== 'start');
  }
  const refused = await withFusionBackup(fusionOn());
  refused.box.refuse = 'Open Fusion first.';
  await refused.a.el('fb-now').click();
  assert.equal(refused.text('fb-message'), 'Error: Open Fusion first.');
  assert.equal(refused.a.el('fusion').hidden, true);
});

test('the Fusion backup says what it waits for and how the last one ended', async () => {
  const { a, box, heard, text, shown } = await withFusionBackup(fusionOn());
  assert.equal(text('fb-text'), 'Your Fusion designs are backed up every week into /exports.\nNext backup: ' + backupDay(NEXT)
    + '.\nLast backup: ' + backupDay(NEXT - 604800) + '. It finished.');
  const last = (outcome, reason = null) => ({ last: { at: 0, outcome, reason } });
  for (const [over, expected] of [
    [{ phase: 'closed' }, /The backup is due\. Open Fusion/],
    [{ phase: 'too_old' }, /Update the add-in/],
    [{ phase: 'busy' }, /waits until Fusion has finished its export/],
    [{ phase: 'later', later: NEXT }, /asks again at /],
    [{ phase: 'no_folder' }, /That folder is empty, is not there, or does not answer\./],
    [{ phase: 'running' }, /It is running now\./],
    [last('stopped'), /It was stopped\./],
    [last('failed', 'memory'), /The export stopped because Fusion is using too much memory\./],
    [last('failed', 'interrupted'), /Fusion closed before the export finished\./],
    [last('failed', 'lost'), /Fusion stopped answering\. Fusion was closed, or the add-in was switched off\./],
    [last('failed', 'failures'), /The export finished with failures\./],
    [last('failed', 'unread'), /could not read every folder or tool library, so designs may be missing\./],
    [last('failed', 'not_known_here'), /The export could not finish\./],
  ]) {
    box.view = fusionOn(over);
    // As the app does it when something happened.
    await heard['fusion-backup']({ payload: null });
    assert.match(text('fb-text'), expected);
    assert.equal(a.el('fb-now').disabled, over.phase === 'running');
  }
  box.view = { ...fusionOff(), state: 'damaged' };
  await a.run('fusionBackupRefresh()');
  assert.equal(shown('fb-damaged'), true);
  assert.equal(shown('fb-on-state'), false);
});

test('an offer for another folder says that it replaces the backup that is on', async () => {
  const { a, box, shown, text } = await withFusionBackup(fusionOn({ offer: 'job-2', output_dir: '\\\\?\\D:\\Exports' }));
  a.run("show('fusion')");
  await settle();
  assert.equal(shown('fb-offer'), true);
  assert.equal(shown('fb-replaces'), true);
  assert.match(text('fb-replaces'), /^This replaces your backup into D:\\Exports\. Its saved files stay/);
  assert.match(html, /<button id="fb-on" type="button" aria-describedby="fb-replaces">/);
  box.view = fusionOff({ offer: 'job-2' });
  await a.run('fusionBackupRefresh()');
  assert.equal(shown('fb-offer'), true);
  assert.equal(shown('fb-replaces'), false);
  assert.equal(text('fb-replaces'), '');
});

test('a Fusion export that could not read every folder is not shown as clean', () => {
  const a = app();
  const words = result => plain(a.run('fusionOutcome(' + JSON.stringify(result) + ')'));
  const clean = result => a.run('fusionClean(' + JSON.stringify(result) + ')');
  assert.match(words({ state: 'done', unread: true })[0], /designs may be missing\.$/);
  assert.equal(clean({ state: 'done', unread: true }), false);
  assert.equal(words({ state: 'done', unread: false })[0], 'The export finished.');
  assert.equal(clean({ state: 'done', unread: false }), true);
  // What stopped it, or failed, is said first.
  assert.match(words({ state: 'failed', reason: 'memory', unread: true })[0], /too much memory/);
  assert.match(words({ state: 'done', counts: { failed: 2 }, unread: true })[0], /finished with failures/);
});

test('Start by itself can be changed while the Fusion backup is on, and an error puts it back', async () => {
  const { a, box, sent, text } = await withFusionBackup(fusionOn({ start_by_itself: true }));
  const checkbox = a.el('fb-by-itself-on');
  assert.equal(checkbox.checked, true);
  checkbox.checked = false;
  box.refuse = 'This could not be saved.';
  await checkbox.change();
  assert.deepEqual(sent('fusion_backup_by_itself'), [{ startByItself: false }]);
  assert.equal(checkbox.checked, true);
  assert.equal(text('fb-message'), 'Error: This could not be saved.');
});

test('the page of a running export says that it is the backup', async () => {
  const { a, text } = await withFusionBackup(fusionOn({ phase: 'running' }));
  a.el('fusion').hidden = false;
  Object.assign(a.context, { agent: busyWithJob, job: progress(true) });
  a.run('fusionMine = { waiting: false, stopping: false }; renderAgent(agent); renderFusionJob(job); fusionRun()');
  assert.match(text('fv-why'), /^This is your Fusion backup\. You cannot use Fusion until it ends/);
});

test('all documents are checked for somebody who has not exported yet, and only for them', async () => {
  const opens = storage => startForm(undefined, storage).a; // As the scripts leave it.
  const first = opens(new Map());
  assert.equal(first.el('o-all').checked, true);
  assert.equal(first.el('o-links-field').hidden, true);
  assert.equal(first.el('o-band-title').textContent, 'Save all your documents');
  assert.equal(first.el('o-count').textContent, 'Counted after you sign in');
  // Some documents were left out last time: the next Start must not take all of them.
  const before = { links: [], outputDir: '/out', step: true, drawings: true, slow: false, waitForAllowance: true, allDocuments: true, skipDocuments: ['a'] };
  const later = opens(new Map([['onshape-requests', JSON.stringify([before])]]));
  assert.equal(later.el('o-all').checked, false);
  assert.equal(later.el('o-links-field').hidden, false);
  assert.equal(later.el('o-band-title').textContent, 'Save documents by link');
});

test('the number of documents and a rough time stand in the band once they were counted', async () => {
  const storage = new Map();
  const { a, changed } = startForm(undefined, storage);
  a.el('o-all').checked = true;
  a.el('o-all').change();
  const text = () => a.el('o-count').textContent + ' | ' + a.el('o-owned').textContent;
  assert.match(text(), /^Counted after you sign in \| A large account can take several days\. /);
  a.run('rememberOwned(formRequest(true), 187)');
  assert.match(text(), /^187 documents \| Roughly 18 days, because Onshape allows only so many files a day\. Counted .+\.$/);
  // Without carrying on after Onshape's breaks, no time is promised for the histories.
  a.el('o-wait').checked = false;
  changed();
  assert.match(text(), /More than one export/);
  a.el('o-wait').checked = true;
  // The count belongs to the choices it was made with.
  a.el('o-company').checked = true;
  changed();
  assert.doesNotMatch(text(), /187/);
  a.el('o-company').checked = false;
  a.el('o-address').value = 'acme.onshape.com';
  changed();
  assert.doesNotMatch(text(), /187/);
  a.el('o-address').value = '';
  changed();
  assert.match(text(), /^187 documents/);
  // Few documents need no break, and one is not many.
  a.run('rememberOwned(formRequest(true), 1)');
  assert.match(text(), /^1 document \| Roughly 5 minutes\. Counted /);
  // Damaged data counts as nothing known.
  storage.set('onshape-owned', '{');
  changed();
  assert.match(text(), /^Counted after you sign in/);
});

test('the band says what will be saved, and counts pasted links', () => {
  const { a, changed } = startForm();
  const what = () => a.el('o-band-what').textContent;
  changed();
  assert.equal(what(), 'You get feature histories, STEP files, drawings as PDF, studios, and uploaded files.');
  a.el('o-shape-formats').value = 'step,parasolid';
  a.el('o-drawings').checked = false;
  a.el('o-versions').value = 'all';
  a.el('o-configurations').checked = true;
  a.el('o-files-card').change();
  assert.equal(what(), 'You get feature histories, STEP files, Parasolid files, studios, and uploaded files. Also named versions and every configuration.');
  a.el('o-all').checked = false;
  a.el('o-all').change();
  assert.equal(a.el('o-count').textContent, 'No links yet');
  a.el('o-links').value = 'https://a\n\nhttps://b\nhttps://a';
  a.el('o-links').input();
  assert.equal(a.el('o-count').textContent, '2 links');
  // No STEP files, no time for them.
  a.el('o-step').checked = false;
  changed();
  assert.equal(a.el('o-owned').textContent, 'Less than an hour.');
});

test('the band goes with the form: no Start above a running export or the list of documents', () => {
  const { a } = startForm();
  a.run("show('onshape')");
  const wide = () => a.el('page').classList.contains('start-page');
  a.run('showStart(true)');
  assert.equal(a.el('o-band').hidden, false);
  assert.equal(wide(), true);
  a.run('beginRun(null)');
  assert.equal(a.el('o-form').hidden, true);
  assert.equal(a.el('o-band').hidden, true);
  assert.equal(wide(), false);
  for (const file of ['app.js', 'choose.js', 'options.js']) assert.doesNotMatch(fs.readFileSync(__dirname + '/' + file, 'utf8'), /\$\('o-form'\)\.hidden = /);
});

test('the band shrinks while the options scroll by, and the page does not jump', () => {
  const { a } = startForm();
  const band = a.el('o-band'), { window } = a.context;
  band.style = {};
  let top = 40;
  band.getBoundingClientRect = () => ({ top });
  Object.defineProperty(band, 'offsetHeight', { get: () => band.classList.contains('scrolled') ? 58 : 200 });
  const scroll = y => { window.scrollY = y; top = Math.max(0, 40 - y); window.onscroll(); };
  scroll(10);
  assert.equal(band.classList.contains('scrolled'), false);
  scroll(300);
  assert.equal(band.classList.contains('scrolled'), true);
  assert.equal(band.style.marginBottom, '156px'); // The usual 14, and what the band gave up.
  window.onresize();
  assert.equal(band.style.marginBottom, '156px');
  scroll(0);
  assert.equal(band.classList.contains('scrolled'), false);
  assert.equal(band.style.marginBottom, '');
  // In the grid the band would leave with its own row.
  assert.ok(html.indexOf('id="o-band"') < html.indexOf('class="o-grid"'));
  assert.match(html, /<button id="o-start"[^>]* form="o-form"/);
});

test('an export of all documents keeps their number, and one without some of them does not', async () => {
  for (const skip of [undefined, ['x']]) {
    const storage = new Map();
    const { a } = startForm(async () => ({}), storage);
    a.run('lastRequest = ' + JSON.stringify({ allDocuments: true, ...(skip ? { skipDocuments: skip } : {}) }));
    a.run("handleEvent({type:'listed', documents: 40, not_owned: 0, trashed: 0})");
    assert.equal(storage.has('onshape-owned'), !skip);
  }
});

test('both rounds have their own bar, and 100% only when nothing is missing', async () => {
  const shapes = { saved: 187, total: 187, done: true };
  const { a, send, shown } = await running(undefined, { saved: 13, skipped: 0, document: { n: 41, total: 187, name: 'Lamp' }, shapes });
  assert.equal(a.el('r-all.progress-text').textContent, 'Shapes 100%');
  assert.equal(a.el('r-all-history.progress-text').textContent, 'Histories 7%');
  assert.ok(shown('r-all-history'));
  send({ ...VIEW, saved: 186, skipped: 0, document: { n: 41, total: 187, name: 'Lamp' }, shapes: { ...shapes, saved: 186 } });
  assert.equal(a.el('r-all.progress-text').textContent, 'Shapes 99%');
  assert.equal(a.el('r-all-history.progress-text').textContent, 'Histories 99%');
  send({ ...VIEW, saved: 312, skipped: 0 });
  assert.equal(a.el('r-all.progress-text').textContent, '100% saved');
  assert.ok(!shown('r-all-history'));
});

test('the next try and the limit it waits for name the same time', async () => {
  const until = new Date(Date.now() + 4 * 3600000).toISOString();
  const { a, send } = await running(undefined, { state: 'waiting', wait: { kind: 'onshape', until }, limits: [LIMIT] });
  const time = a.run('waitUntil(' + JSON.stringify(until) + ')');
  const back = () => a.el('r-limit-list').children.map(row => row.children[1].textContent);
  assert.equal(a.el('r-more-name').textContent, 'Next try at ' + time);
  assert.deepEqual(back(), ['used up, next try ' + a.run('waitUntil(' + JSON.stringify(until) + ", 'short')")]);
  // Another time was expected for the same limit: still one time on the page.
  send({ ...VIEW, state: 'waiting', wait: { kind: 'onshape', until }, limits: [{ ...LIMIT, back_at: Date.now() + 3600000 }] });
  assert.deepEqual(back(), ['used up, next try ' + a.run('waitUntil(' + JSON.stringify(until) + ", 'short')")]);
  // No connection says nothing about the limit.
  send({ ...VIEW, state: 'waiting', wait: { kind: 'network', until }, limits: [LIMIT] });
  assert.deepEqual(back(), ['used up, back later']);
});

test('what is saved right now is named before the first detail about it arrives', async () => {
  const { a } = await running();
  assert.equal(a.el('r-step-row').title, 'Saving Jaw');
  assert.equal(a.el('r-step').textContent, 'Saving');
});

test('the rows under Right now change at most once a second, and a step that is over sooner is left out', async () => {
  const { a, text } = await running();
  const at = (ms, now) => {
    a.context.now = { attempt: 1, attempts: 5, answered: false, since: T + ms, heard: T + ms, ...now };
    a.run(`if (now.doing) runNow = { type: 'now', ...now }; renderSeconds(${T + ms})`);
    return ['r-doing', 'r-step', 'r-time-so-far', 'r-more-name', 'r-more-number'].map(text).join('|');
  };
  a.run('calm = null');
  assert.equal(at(0, { doing: 'geometry', bytes: 1048576 }), 'Vise|Saving|0:00|Received|1.0 MB');
  // The next file of the same design goes on counting, with the new size a second later.
  assert.equal(at(400, { doing: 'file', bytes: 2097152 }), 'Vise|Saving|0:00|Received|1.0 MB');
  assert.equal(at(1000, {}), 'Vise|Saving|0:01|Received|2.0 MB');
  // Half a second of something else is not shown.
  assert.equal(at(2000, { doing: 'tabs' }), 'Vise|Saving|0:02|Received|2.0 MB');
  assert.equal(at(2500, { doing: 'file', bytes: 3145728 }), 'Vise|Saving|0:02|Received|2.0 MB');
  assert.equal(at(3000, {}), 'Vise|Saving|0:03|Received|3.0 MB');
  assert.equal(at(4000, { doing: 'make_step' }), 'Vise|Saving|0:04|Received|3.0 MB');
  assert.equal(at(5000, {}), 'Vise|Waiting|0:01||');
  // One short design after the other: a name every three seconds.
  const names = new Set();
  for (let i = 0; i < 60; i++) names.add(at(5200 + 200 * i, { doing: 'document', name: 'D' + i }).split('|')[0]);
  assert.ok(names.size >= 3 && names.size <= 5, [...names].join());
  // A pause is shown at once.
  a.run('runNow = null; setPaused(true)');
  assert.match(at(17300, {}), /^Paused by you\|Waiting\|/);
});

test('a snapshot of the same work is drawn at most once a second, a new state at once', async () => {
  const { a, text } = await running();
  const take = (view, ms) => { a.context.sent = { ...VIEW, ...view }; a.run(`takeView(sent, ${T + ms})`); return text('r-saved'); };
  a.run(`runDrawn = ${T}`);
  assert.equal(take({ saved: 12 }, 400), '13 of 312 documents');
  assert.equal(take({ saved: 13 }, 1000), '15 of 312 documents');
  assert.equal(take({ saved: 14, state: 'waiting', wait: { kind: 'network' } }, 1100), '16 of 312 documents');
});

test('a long name stands on one line, cut in the middle, with the whole name to read', async () => {
  const { a, send } = await running();
  const name = 'Gearbox housing, second supplier variant, rev 17 LEFT';
  send({ ...VIEW, document: { ...VIEW.document, name } });
  const node = a.el('r-document');
  assert.equal(node.title, name);
  assert.deepEqual(node.children.map(part => part.className), ['cut-head', 'cut-tail']);
  assert.equal(node.children.map(part => part.textContent).join(''), name);
  assert.equal(node.children[1].textContent, ' 17 LEFT');
  for (const rule of [/\.cut \{[^}]*white-space: pre/, /\.r-rows > p \{[^}]*height: 22px[^}]*white-space: nowrap/, /\.r-rows \.number \{[^}]*tabular-nums/]) assert.match(css, rule);
});

test('the document list shows whole rows only', async () => {
  const { a } = await running();
  const list = a.el('r-list');
  Object.assign(list, { clientHeight: 300, scrollHeight: 5000, offsetTop: 80 });
  a.el('r-all').clientHeight = 400;
  a.run('for (const r of listRows) r.row.offsetHeight = 29;');
  a.run('fitList()');
  assert.equal(list.style.maxHeight, '290px');
  // All of them fit: no height is set.
  Object.assign(list, { scrollHeight: 300 });
  a.el('r-all').clientHeight = 401;
  a.run('fitList()');
  assert.equal(list.style.maxHeight, '');
});

test('Stop before event subscription finishes prevents a late start', async () => {
  for (const button of ['o-stop', 'r-stop']) {
    let subscribe;
    let starts = 0;
    const a = app(async cmd => { if (cmd === 'onshape_start') starts++; return {}; },
      () => new Promise(resolve => { subscribe = resolve; }));
    const started = a.run("startOnshape({links:['a'], outputDir:'/exports'})");
    await a.el(button).click();
    subscribe(() => {});
    await started;
    assert.equal(starts, 0, button);
    assert.equal(a.run('onshapeRunning'), false);
    assert.equal(a.el('o-stop').hidden, true);
  }
});

test('a Stop refused during startup is held until that start answers', async () => {
  for (const button of ['o-stop', 'r-stop']) {
    let reply;
    let stops = 0;
    const a = app(cmd => {
      if (cmd === 'onshape_start') return new Promise(resolve => { reply = resolve; });
      if (cmd === 'onshape_stop') return ++stops > 1;
      return {};
    });
    await a.run('eventsReady');
    await new Promise(setImmediate);
    const started = a.run("startOnshape({links:['a'], outputDir:'/exports'})");
    await new Promise(setImmediate);
    await a.el(button).click();
    assert.equal(stops, 1);
    reply();
    await started;
    assert.equal(stops, 2, button);
    a.run("handleEvent({type:'ended', state:'canceled'})");
    assert.equal(a.run('onshapeRunning'), false);
  }
});

test('an accepted Stop is not sent again when startup answers', async () => {
  let reply;
  let stops = 0;
  const a = app(cmd => {
    if (cmd === 'onshape_start') return new Promise(resolve => { reply = resolve; });
    if (cmd === 'onshape_stop') { stops++; return true; }
    return {};
  });
  await a.run('eventsReady');
  await new Promise(setImmediate);
  const started = a.run("startOnshape({links:['a'], outputDir:'/exports'})");
  await new Promise(setImmediate);
  await a.el('r-stop').click();
  reply();
  await started;
  assert.equal(stops, 1);
});

test('a delayed recovery lookup cannot restart an export after the person presses Stop', async () => {
  let lookup;
  let starts = 0;
  const a = app(cmd => {
    if (cmd === 'onshape_unfinished') return new Promise(resolve => { lookup = resolve; });
    if (cmd === 'onshape_start') starts++;
    return true;
  });
  await a.run('eventsReady');
  await new Promise(setImmediate);
  await a.el('r-stop').click();
  lookup({ ...ALL, paused: false });
  await new Promise(setImmediate);
  assert.equal(starts, 0);
});

test('a recovery retry keeps the chosen screen and minute pacing', async () => {
  let attempts = 0;
  const a = app(cmd => {
    if (cmd === 'onshape_unfinished') return { ...ALL, paused: false };
    if (cmd === 'onshape_start') { attempts++; throw Error('The folder does not answer.'); }
    return true;
  });
  await a.run('eventsReady');
  await new Promise(setImmediate);
  assert.equal(attempts, 1);
  const retry = [...a.timers.values()].find(timer => timer.ms === 60000);
  assert.ok(retry);
  a.run("show('home')");
  await retry.fn();
  await new Promise(setImmediate);
  assert.equal(attempts, 2);
  assert.equal(a.el('home').hidden, false);
  assert.equal(a.el('onshape').hidden, true);
  assert.ok([...a.timers.values()].some(timer => timer.ms === 60000));
});

test('startup registers Stop before the folder is looked at, and remembers only after it', () => {
  const source = fs.readFileSync(__dirname + '/../app/src/onshape.rs', 'utf8');
  const start = source.slice(source.indexOf('pub fn start_export('), source.indexOf('pub fn onshape_pace('));
  const look = start.indexOf('usable_folder(');
  assert.ok(look > 0);
  assert.ok(start.indexOf('*running = Some(Running') < look);
  // A folder that is not there must not use up the date of a backup, or replace an unfinished export.
  assert.ok(start.indexOf('unattended::remember(') > look);
  assert.ok(start.indexOf('backup::began(') > look);
});
