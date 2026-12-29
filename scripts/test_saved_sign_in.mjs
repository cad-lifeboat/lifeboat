// Signs in again with a password that a real browser has saved, on a page like Onshape's own, while
// another window is in front. Everything is on this computer: the browser is told that
// cad.onshape.com is here, and the account is made up.
// The password is saved the way a person does it: with the browser's own Save button, which needs a
// desktop (on Linux xvfb-run and xdotool). Pictures of that go to WORK_DIR/pictures.
//   node scripts/test_saved_sign_in.mjs ONSHAPE_EXPORT BROWSER [WORK_DIR]
import { execFileSync, spawn } from 'node:child_process';
import { createHash, X509Certificate } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { createServer } from 'node:https';
import { createServer as plainServer } from 'node:http';
import { tmpdir } from 'node:os';
import { basename, dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const [tool, browser, where] = process.argv.slice(2);
const work = where ? resolve(where) : mkdtempSync(join(tmpdir(), 'sign-in-'));
mkdirSync(work, { recursive: true });
const NAME = 'someone@example.com', PASSWORD = 'made-up-Horse-9';
const wait = ms => new Promise(done => setTimeout(done, ms));
const until = async (what, look, seconds = 60) => {
  for (const end = Date.now() + seconds * 1000; Date.now() < end; await wait(200)) {
    const found = await look();
    if (found) return found;
  }
  throw Error('Not in time: ' + what);
};
const check = (ok, what) => { if (!ok) throw Error(what); console.log('ok: ' + what); };

// The page: two steps, a button that is off until the field is filled, and a shift while it loads.
const PAGE = `<!doctype html><title>Sign in</title><body style="font:20px sans-serif"><div id="gap"></div>
<form id="f" method="post" action="/signin"><input name="username" autocomplete="username" type="text" style="width:300px;height:40px">
<div id="two"></div><button id="b" type="button" disabled style="width:300px;height:40px">Continue</button></form><script>
const f = document.getElementById('f'), b = document.getElementById('b'), two = document.getElementById('two');
let step = 1;
setTimeout(() => { document.getElementById('gap').style.height = '80px'; }, 700);
setInterval(() => { b.disabled = !f.querySelector(step === 1 ? '[name=username]' : '[name=password]').value; }, 100);
b.onclick = () => {
  if (step === 2) return f.submit();
  step = 2;
  two.innerHTML = '<input name="password" autocomplete="current-password" type="password" style="width:300px;height:40px">';
  b.textContent = 'Sign in';
};
</script>`;
const seen = { sent: 0, wrong: 0, keys: 0, signedIn: false, refuse: false };
execFileSync('openssl', ['req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '2', '-subj', '/CN=cad.onshape.com',
  '-addext', 'subjectAltName=DNS:cad.onshape.com', '-keyout', 'key.pem', '-out', 'cert.pem'],
{ cwd: work, stdio: 'ignore', env: { ...process.env, MSYS_NO_PATHCONV: '1', MSYS2_ARG_CONV_EXCL: '*' } });
const cert = readFileSync(join(work, 'cert.pem'));
const pin = createHash('sha256').update(new X509Certificate(cert).publicKey.export({ type: 'spki', format: 'der' })).digest('base64');
const server = createServer({ cert, key: readFileSync(join(work, 'key.pem')) }, (request, response) => {
  const send = (status, body, headers = {}) => { response.writeHead(status, { 'content-type': 'text/html', ...headers }); response.end(body); };
  if (request.method === 'POST' && request.url === '/signin') {
    let body = '';
    request.on('data', part => { body += part; });
    request.on('end', () => {
      const form = new URLSearchParams(body);
      seen.sent += 1;
      if (form.get('username') !== NAME || form.get('password') !== PASSWORD) seen.wrong += 1;
      if (seen.refuse) return send(200, '<title>No</title><div role="alert">This password is not right.</div>' + PAGE);
      seen.signedIn = true;
      send(302, '', { location: '/documents' });
    });
  } else if (request.url.includes('/users/sessioninfo')) {
    if (seen.signedIn) send(200, '{"id":"0123456789abcdef01234567","name":"Someone"}', { 'content-type': 'application/json' });
    else send(204, '');
  } else if (request.url.startsWith('/signin')) send(200, PAGE);
  else if (request.url.startsWith('/api')) send(404, '{"message":"Not here","status":404}', { 'content-type': 'application/json' });
  else send(200, '<title>Documents</title>Here');
});
await new Promise(done => server.listen(0, '127.0.0.1', done));
// The window in front: it reports every key and click it gets.
const front = plainServer((request, response) => {
  if (request.url === '/key') seen.keys += 1;
  response.end(`<title>In front</title><textarea autofocus></textarea><script>for (const e of ['keydown', 'mousedown', 'input']) addEventListener(e, () => fetch('/key'))</script>`);
});
await new Promise(done => front.listen(0, '127.0.0.1', done));

const children = [];
function open(profile, url, extra = []) {
  const child = spawn(browser, ['--user-data-dir=' + profile, '--remote-debugging-port=0', '--remote-allow-origins=http://127.0.0.1',
    '--no-first-run', '--no-default-browser-check', '--password-store=basic', '--use-mock-keychain', '--window-size=900,700',
    ...(process.platform === 'linux' ? ['--no-sandbox'] : []),
    '--host-resolver-rules=MAP cad.onshape.com:443 127.0.0.1:' + server.address().port, '--ignore-certificate-errors-spki-list=' + pin, ...extra, url], { stdio: 'ignore' });
  child.gone = new Promise(done => child.once('exit', done));
  children.push(child);
  return child;
}
async function connect(profile) {
  const file = join(profile, 'DevToolsActivePort');
  const port = await until('the browser', () => existsSync(file) && readFileSync(file, 'utf8').split('\n')[0]);
  const page = await until('a page', async () => (await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()).find(t => t.type === 'page'));
  const socket = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((done, no) => { socket.onopen = done; socket.onerror = no; });
  let id = 0;
  const open = new Map();
  socket.onmessage = ({ data }) => { const m = JSON.parse(data); open.get(m.id)?.(m.result ?? {}); open.delete(m.id); };
  const call = (method, params = {}) => new Promise(done => { open.set(++id, done); socket.send(JSON.stringify({ id, method, params })); });
  const value = async expression => (await call('Runtime.evaluate', { expression, returnByValue: true })).result?.value;
  const click = async what => {
    const { x, y } = await until(what, () => value(`(() => { const e = document.querySelector(${JSON.stringify(what)}); if (!e || e.disabled) return null; const r = e.getBoundingClientRect(); return { x: r.x + 80, y: r.y + 15 }; })()`));
    for (const type of ['mousePressed', 'mouseReleased']) await call('Input.dispatchMouseEvent', { type, x, y, button: 'left', clickCount: 1 });
  };
  const type = async text => {
    for (const key of text) { await call('Input.dispatchKeyEvent', { type: 'keyDown', text: key, key }); await call('Input.dispatchKeyEvent', { type: 'keyUp', key }); }
  };
  // On a busy computer the page can miss the first click or key.
  const fill = async (what, text) => {
    const now = () => value(`document.querySelector(${JSON.stringify(what)}).value`);
    for (let n = 0; n < 5; n += 1) {
      await click(what);
      await until('the cursor in ' + what, () => value(`document.activeElement === document.querySelector(${JSON.stringify(what)})`), 5).catch(() => {});
      await value(`document.querySelector(${JSON.stringify(what)}).select()`);
      await type(text);
      if (await now() === text) return;
      await wait(1000);
    }
    throw Error('The page does not take the text for ' + what);
  };
  return { call, value, click, fill, close: async () => { await Promise.race([call('Browser.close'), wait(2000)]); socket.close(); } };
}

// Presses Save in the browser's "Save password?" prompt. On Windows and macOS the system's own
// accessibility interface finds the button by its name; on Linux it is the blue one.
async function pressSave() {
  const here = join(dirname(fileURLToPath(import.meta.url)), 'shots'), pictures = join(work, 'pictures');
  mkdirSync(pictures, { recursive: true });
  if (process.platform === 'darwin') execFileSync('bash', [join(here, 'press_save.sh'), pictures], { stdio: 'inherit' });
  else if (process.platform === 'win32') {
    execFileSync('powershell', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', join(here, 'press_save.ps1'),
      '-Browser', basename(browser, '.exe'), '-Out', pictures], { stdio: 'inherit' });
  } else {
    const [x, y] = await until('the Save button', () => {
      execFileSync('import', ['-window', 'root', join(pictures, 'save-prompt.png')]);
      return blueButton(join(pictures, 'save-prompt.png'));
    }, 30);
    execFileSync('xdotool', ['mousemove', String(x), String(y), 'sleep', '1', 'click', '1']);
    await wait(1500);
    execFileSync('import', ['-window', 'root', join(pictures, 'save-prompt-after.png')]);
  }
}
// The middle of the first solid blue area of at least 40 x 20 pixels.
function blueButton(picture) {
  const width = +execFileSync('identify', ['-format', '%w', picture]);
  const data = execFileSync('convert', [picture, '-depth', '8', 'rgb:-'], { maxBuffer: 1 << 26 });
  const blue = (x, y) => { const i = 3 * (y * width + x); return data[i] < 40 && data[i + 1] > 60 && data[i + 1] < 120 && data[i + 2] > 180; };
  for (let y = 0; (y + 20) * width * 3 < data.length; y += 4) {
    for (let x = 0, run = 0; x < width; x += 1) {
      run = blue(x, y) ? run + 1 : 0;
      if (run === 40 && blue(x - 39, y + 19) && blue(x, y + 19)) return [x - 20, y + 10];
    }
  }
  return null;
}

// Somebody signs in once, and the browser saves the password.
async function save(profile) {
  const child = open(profile, 'https://cad.onshape.com/signin');
  const page = await connect(profile);
  await until('the sign-in page', () => page.value("location.pathname === '/signin' && !!document.querySelector('[name=username]')"));
  await wait(1500);
  await page.fill('[name=username]', NAME);
  await page.click('#b');
  await wait(500);
  await page.fill('[name=password]', PASSWORD);
  await page.click('#b');
  await until('the documents', () => page.value("location.pathname === '/documents'"));
  await wait(2000);
  await pressSave();
  await wait(3000);
  await page.close();
  await Promise.race([child.gone, wait(8000)]);
  rmSync(join(profile, 'DevToolsActivePort'), { force: true });
}

// The real program, with the browser in the back.
async function run(profile, name, done) {
  Object.assign(seen, { sent: 0, wrong: 0, keys: 0, signedIn: false });
  const child = open(profile, 'about:blank');
  await until('the browser', () => existsSync(join(profile, 'DevToolsActivePort')));
  await wait(1500);
  const other = open(join(work, name + '-front'), `http://127.0.0.1:${front.address().port}/`);
  await wait(4000);
  let said = '';
  const program = spawn(tool, ['--json', '--keep-browser', '--sign-in-again', '--profile', profile, '--out', join(work, name + '-out'),
    'https://cad.onshape.com/documents/0123456789abcdef01234567/w/0123456789abcdef01234567']);
  children.push(program);
  for (const from of [program.stdout, program.stderr]) from.on('data', part => { said += part; });
  try {
    await until(name, () => done(said), 90);
    // Time for a second try, which must not come.
    await wait(name === 'works' ? 1000 : 15000);
  } catch (e) {
    throw Error(e.message + '\n' + said.slice(-3000));
  } finally {
    for (const c of [program, other, child]) { c.kill(); await Promise.race([c.gone ?? wait(500), wait(5000)]); }
    rmSync(join(profile, 'DevToolsActivePort'), { force: true });
  }
  check(!said.includes(PASSWORD) && !said.includes(NAME), name + ': neither the name nor the password is said');
  check(seen.keys === 0, name + ': the window in front got no key and no click');
}

let failed = false;
try {
  const saved = join(work, 'profile'), empty = join(work, 'empty');
  await save(saved);
  check(seen.sent === 1 && !seen.wrong, 'signed in by hand once');
  await run(saved, 'works', () => seen.signedIn);
  check(seen.sent === 1 && !seen.wrong, 'the saved password signs in, with one press');
  seen.refuse = true;
  await run(saved, 'refused', said => said.includes('did not get through'));
  check(seen.sent === 1, 'a refused password is sent once');
  await run(saved, 'restarted', said => said.includes('did not get through'));
  check(seen.sent === 0, 'it is not sent again after a restart');
  await run(empty, 'nothing saved', said => said.includes('no saved password'));
  check(seen.sent === 0, 'without a saved password nothing is sent');
} catch (e) {
  failed = true;
  console.error(e.message, { ...seen });
}
for (const child of children) child.kill();
process.exit(failed ? 1 : 0);
