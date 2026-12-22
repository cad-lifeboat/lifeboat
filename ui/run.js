// The page of a running Onshape export: what the plan is, where it is, how long it takes, what it is doing now, and the controls.
// renderRun(view) draws one snapshot; it keeps no state of its own except what the person opened.
const RUN_STEPS = [
  ['sign_in', 'Sign in to Onshape'],
  ['count', 'Find your documents'],
  ['save', 'Save the documents'],
  ['wait', 'Wait for Onshape when it needs a break'],
  ['check', 'Check the saved files'],
  ['done', 'Done'],
];

function plural(n, word) { return n + ' ' + word + (n === 1 ? '' : 's'); }

// A range from the run's own speed. Never a number before there is enough to go on.
function timeLeft(view) {
  if (view.eta_after_break) return 'I’ll know after Onshape’s first break.';
  if (!view.eta) return 'I’ll know after the first ' + (view.eta_after || 25) + ' documents.';
  // One unit for both ends, chosen by the longer one.
  const { low_hours: from, high_hours: to } = view.eta;
  const [unit, size, step] = to < 1.5 ? ['minute', 1 / 60, 5] : to < 36 ? ['hour', 1, 1] : ['day', 24, 1];
  const low = Math.max(step, Math.floor(from / size / step) * step);
  const high = Math.max(step, Math.ceil(to / size / step) * step);
  const text = low >= high ? plural(high, unit) : low + ' to ' + plural(high, unit);
  return 'About ' + text + (view.eta.mostly_waiting ? ', most of it waiting for Onshape' : '');
}

// "3:40 PM", with the day when it is not today.
function waitUntil(iso) {
  const at = new Date(iso);
  if (isNaN(at)) return iso;
  const time = at.toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });
  return at.toDateString() === new Date().toDateString() ? time : at.toLocaleDateString([], { weekday: 'long' }) + ', ' + time;
}

// What the check of the saved files found, for the end.
function checkResult(check) {
  return plural(check.files, 'file') + ' checked, ' + (check.not_right ? check.not_right + ' not right' : 'all right');
}

// The headline with what is happening and the reason.
function runWords(view) {
  const total = view.document ? view.document.total : 0;
  // Folders that did not open, and tabs that are not saved, are said with the end.
  const check = view.check;
  const checked = check && check.files ? ' Saved files: ' + checkResult(check) + (check.not_right ? '; those were saved once more.' : '.') : '';
  const leftOut = checked + notOpenedText(onshapeListed) + (onshapeSummary?.notSaved ? ' Not saved: ' + onshapeSummary.notSaved + '.' : '');
  switch (view.state) {
    case 'sign_in':
      if (view.step === 'sign_in') return ['Please sign in to Onshape', 'Sign in to Onshape in the browser window that CAD Lifeboat opened. The export then goes on by itself.'];
      return ['Please sign in to Onshape', 'Onshape has ended your sign-in. Sign in again in the browser window that CAD Lifeboat opened. The export then goes on by itself.'];
    case 'paused':
      return ['Paused', 'Nothing new starts until you choose Resume. Your sign-in stays, and so does everything saved so far.'];
    case 'waiting':
      if (view.wait.kind === 'held') return [view.wait.reason || 'Paused by another program on this computer', 'Nothing is wrong: your sign-in and everything saved so far stay. The export goes on by itself after this pause.'];
      if (view.wait.kind === 'network') return ['Waiting for the internet', 'Onshape cannot be reached right now. CAD Lifeboat keeps trying and goes on by itself.'];
      if (view.wait.kind === 'list') return ['Waiting for your list of documents', 'Onshape did not send the list of your documents. CAD Lifeboat tries again and goes on by itself.'];
      if (view.wait.kind === 'refused') return ['Waiting before the next try', 'Onshape refuses one tab after another the same way. CAD Lifeboat tries again in an hour, and goes on by itself.'];
      return ['Waiting for Onshape', (view.wait.per_round ? 'Onshape allows about ' + view.wait.per_round + ' tabs at a time, then it needs a break.' : 'Onshape needs a break before it gives out more.') + ' The export goes on by itself; you can leave.'];
    case 'stopped':
      return ['Stopped: ' + (view.saved + view.skipped) + ' of ' + plural(total, 'document') + ' saved', (view.message || 'Everything saved so far is in the folder.') + ' Choose Resume to go on where it stopped.'];
    case 'finished':
      if (view.failed) return [view.saved + view.skipped + ' of ' + plural(total, 'document') + ' saved', plural(view.failed, 'document') + ' could not be saved completely. The reasons are below; “Try again” tries only those.' + leftOut];
      if (view.message) return ['Not everything was saved', view.message];
      if (!total) return ['Nothing to save', onshapeListed ? listedText(onshapeListed) : 'No documents were found.'];
      return ['All ' + plural(total, 'document') + ' saved', 'You can open the folder now.' + leftOut];
    default:
      if (view.step === 'sign_in') return ['Opening Onshape', 'CAD Lifeboat opens its own browser window. The first time, you sign in to Onshape there.'];
      if (view.step === 'check') return ['Checking the saved files', 'CAD Lifeboat looks at every file it saved, on your computer only. A missing or damaged file is saved once more.'];
      if (view.step === 'count') return ['Finding your documents', 'CAD Lifeboat reads the list of your documents, to know how much there is to save.'];
      return ['Saving your documents', 'You can leave. CAD Lifeboat goes on by itself, also when Onshape needs a break.'];
  }
}

function runNode(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text != null) node.textContent = text;
  return node;
}

// "45 seconds", "12 minutes 5 seconds", "1 hour 30 minutes".
function span(seconds) {
  const s = Math.max(0, Math.round(seconds));
  const hours = Math.floor(s / 3600), minutes = Math.floor(s % 3600 / 60), rest = s % 60;
  if (hours) return plural(hours, 'hour') + (minutes ? ' ' + plural(minutes, 'minute') : '');
  if (minutes) return plural(minutes, 'minute') + (rest ? ' ' + plural(rest, 'second') : '');
  return plural(s, 'second');
}

// The same with its seconds, however long it is, for the line that shows that the app is alive.
function running(since, now) {
  const s = Math.max(0, Math.floor((now - since) / 1000));
  return s < 3600 ? span(s) : Math.floor(s / 3600) + ' h ' + Math.floor(s % 3600 / 60) + ' min ' + s % 60 + ' s';
}

// What is being fetched, and what Onshape is making: [text, whether Onshape works on it first].
function doingWords(now, view) {
  const document = view.document?.name;
  const part = now.name || view.part?.name || document;
  const of = (what, name) => what + (name ? ' of ' + name : '');
  switch (now.doing) {
    case 'sign_in': return ['Checking your sign-in to Onshape'];
    case 'connect': return ['Checking the connection to Onshape'];
    case 'list': return ['Looking for your documents'];
    case 'document': return ['Opening ' + (now.name || document || 'the next document')];
    case 'tabs': return ['Looking at what is in ' + (now.name || document || 'your documents')];
    case 'geometry': return [of('Downloading the shape', part)];
    case 'make_step': return [of('the STEP file', part), true];
    case 'load_step': return [of('Downloading the STEP file', part)];
    case 'make_assembly': return ['the STEP file of the assembly' + (part ? ' ' + part : ''), true];
    case 'load_assembly': return ['Downloading the STEP file of the assembly' + (part ? ' ' + part : '')];
    case 'make_drawing': return ['the PDF of the drawing' + (part ? ' ' + part : ''), true];
    case 'load_drawing': return ['Downloading the PDF of the drawing' + (part ? ' ' + part : '')];
    case 'file': return ['Downloading the file' + (part ? ' ' + part : '')];
    default: return ['Working with Onshape'];
  }
}

const SILENT = 30000;

// The one line that is true at this second. `now` is what the app reported last; the time is counted here.
function rightNow(view, now, at) {
  const wait = view.wait;
  if (view.state === 'finished' || view.state === 'stopped') return '';
  if (view.state === 'waiting') return wait.since ? 'Waiting since ' + waitUntil(wait.since) + ', ' + running(wait.since, at) + ' so far' : 'Waiting for the next try';
  if (view.state === 'sign_in') {
    const asked = (view.history || []).find(h => h.what === 'sign_in_needed' || h.what === 'signed_in');
    return 'Waiting for your sign-in' + (asked?.what === 'sign_in_needed' ? ', ' + running(asked.at, at) + ' so far' : '');
  }
  // What was under way when the person chose Pause is still finished.
  const busy = now && !now.answered && !now.retry_at;
  if (view.state === 'paused' && !busy) return 'Paused by you' + (view.pausedAt ? ' since ' + waitUntil(view.pausedAt) + ', ' + running(view.pausedAt, at) + ' so far' : '');
  if (view.step === 'check') return 'Reading the saved files on this computer' + (view.check ? ': tab ' + view.check.n + ' of ' + view.check.total : '');
  if (!now) return view.step === 'sign_in' ? 'Opening the browser window' : 'Getting ready';
  // `attempt` is the try that runs or just failed; the next one is told.
  const next = now.attempts > now.attempt ? ' (try ' + (now.attempt + 1) + ' of ' + now.attempts + ')' : '';
  const inTime = until => { const s = Math.ceil((until - at) / 1000); return s > 0 ? 'in ' + span(s) : 'now'; };
  if (now.retry_at) return 'The connection to Onshape failed. Trying again ' + inTime(now.retry_at) + next;
  const heard = Math.max(now.heard || 0, now.since || 0);
  if (!now.answered && heard && at - heard >= SILENT) {
    const text = 'No answer from Onshape for ' + running(heard, at) + '.';
    if (!now.gives_up) return text;
    return text + (next ? ' Trying again ' + inTime(now.gives_up) + next : ' This is the last try; it ends ' + inTime(now.gives_up));
  }
  const [what, making] = doingWords(now, view);
  const time = now.since ? running(now.since, at) : '';
  if (making) return 'Onshape is making ' + what + (time ? ': ' + time + ' so far' : '') + '; big parts take a few minutes';
  const parts = [now.found != null && now.found + ' found so far', now.bytes && size(now.bytes), time].filter(Boolean);
  return what + (parts.length ? ': ' + parts.join(', ') : '');
}

function setText(id, text) { if ($(id).textContent !== text) $(id).textContent = text; }

// Everything that counts. Runs by itself, so the page is right even when a download hangs.
function renderSeconds(at = Date.now()) {
  const view = shownRun();
  if (!view) return;
  const doing = rightNow(view, runNow, at);
  $('r-right-now').hidden = !doing;
  setText('r-doing', doing);
  renderNextTry(view, at);
  const last = view.last_saved;
  $('r-last').hidden = !last || !doing;
  if (last) setText('r-last', 'Last saved: ' + last.name + ', ' + (at - last.at < 1000 ? 'just now' : span(at - last.at < 3600000 && at - last.at >= 60000 ? Math.floor((at - last.at) / 60000) * 60 : (at - last.at) / 1000) + ' ago'));
}

// "Next try: 3:40 PM, in 12 minutes 4 seconds", counting down, so that a wait looks alive.
function renderNextTry(view, now = Date.now()) {
  const row = $('r-next');
  const until = view.state === 'waiting' && view.wait.until ? new Date(view.wait.until) : null;
  const held = view.state === 'waiting' && view.wait.kind === 'held';
  row.hidden = !(view.state === 'waiting');
  if (row.hidden) return;
  if (!until || isNaN(until)) { setText('r-next', held ? 'Goes on as soon as that program allows it' : 'Next try: within a minute'); return; }
  const seconds = Math.max(0, Math.round((until - now) / 1000));
  setText('r-next', (held ? 'Goes on: ' : 'Next try: ') + waitUntil(view.wait.until) + (seconds ? ', in ' + span(seconds) : ', now'));
}

// One row of "What happened": [mark, text, more].
function historyWords(entry) {
  const name = entry.name || 'a tab';
  const took = entry.seconds ? ', ' + span(entry.seconds) : '';
  const waited = { onshape: 'for Onshape', network: 'for the internet', list: 'for your list of documents', refused: 'after Onshape refused several tabs', held: 'for another program on this computer', sign_in: 'for your sign-in' };
  switch (entry.what) {
    case 'saved': return ['✓', 'Saved ' + name];
    case 'failed': return ['!', 'Could not save ' + name, entry.detail];
    case 'waited': return ['◷', 'Waited ' + (waited[entry.detail] || 'for the next try') + took];
    case 'tried_again': return ['↻', 'Tried again' + (entry.name ? ': ' + entry.name : '')];
    case 'sign_in_needed': return ['●', 'Onshape asked for your sign-in'];
    case 'signed_in': return ['✓', 'You signed in to Onshape'];
    case 'browser_opened': return ['↻', 'Opened the browser window again'];
    case 'held': return ['◷', entry.detail || 'Paused by another program on this computer'];
    default: return ['●', entry.name || entry.detail || 'Went on'];
  }
}

function renderHistory(entries) {
  $('r-happened').hidden = !entries.length;
  $('r-history').replaceChildren(...entries.slice(0, 20).map(entry => {
    const [mark, text, more] = historyWords(entry);
    const row = runNode('li', entry.what === 'failed' ? 'failed' : mark === '✓' ? 'saved' : '');
    const what = runNode('span', 'what', text);
    if (more) what.append(runNode('span', '', more));
    row.append(runNode('span', 'mark', mark), what, runNode('span', 'when', waitUntil(entry.at)));
    return row;
  }));
}

function renderRun(view) {
  const [headline, why] = runWords(view);
  const finished = view.state === 'finished';
  const ended = finished || view.state === 'stopped';
  const box = $('r-now');
  box.className = 'r-now is-' + view.state + (finished && (view.failed || view.message) ? ' some-failed' : '');
  $('r-headline').textContent = headline;
  $('r-why').textContent = why;

  const pause = $('r-pause');
  pause.hidden = finished || view.state === 'sign_in';
  pause.parentNode.hidden = pause.hidden;
  pause.textContent = view.state === 'paused' || view.state === 'stopped' ? 'Resume' : 'Pause';
  $('r-pause-hint').hidden = pause.hidden;
  $('r-pause-hint').textContent = view.state === 'paused' || view.state === 'stopped' ? 'Goes on where it stopped.' : 'Pauses at once. The browser stays open.';
  $('r-stop').hidden = ended;
  $('r-stop').parentNode.hidden = ended;
  $('r-stop-hint').hidden = ended;
  $('r-open').className = finished ? 'big calm' : '';
  $('r-more').hidden = !ended;
  $('r-browser').hidden = view.state !== 'sign_in';
  // One thing to do: sign in.
  $('r-open').parentNode.hidden = view.state === 'sign_in';
  $('r-browser').parentNode.hidden = $('r-browser').hidden;
  renderHistory(view.history || []);

  const at = view.document;
  $('r-where').hidden = !at || !at.total;
  if (at && at.total) {
    const done = view.saved + view.skipped + view.failed;
    // Before the first tab is saved there is no current document.
    $('r-document').textContent = finished || view.step === 'check' || !at.n ? plural(at.total, 'document') : 'Document ' + at.n + ' of ' + at.total + (at.name ? ': ' + at.name : '');
    $('r-part').textContent = !finished && view.part ? 'Tab ' + view.part.n + ' of ' + view.part.total + ': ' + view.part.name : '';
    $('r-part').hidden = finished || !view.part;
    // The bar moves only by what is saved, and shows nothing while the documents are still being looked for.
    const saved = view.saved + view.skipped;
    setProgress($('r-where'), saved, at.total, Math.floor(100 * saved / at.total) + '%');
    $('r-where').querySelector('.progress').hidden = view.step === 'count' || view.step === 'sign_in';
    for (const [id, value] of [['r-saved', view.saved], ['r-left', at.total - done], ['r-skipped', view.skipped], ['r-failed', view.failed]]) $(id).textContent = String(value);
    $('r-failed').parentNode.className = view.failed ? 'bad' : '';
  }
  if (view.step === 'check' && view.check) {
    $('r-part').textContent = 'Checking tab ' + view.check.n + ' of ' + view.check.total;
    $('r-part').hidden = false;
  }
  $('r-time').hidden = ended || view.step === 'check';
  $('r-time-left').textContent = timeLeft(view);

  const order = ['sign_in', 'count', 'save', 'check', 'done'];
  const now = finished ? order.length : order.indexOf(view.step);
  $('r-plan').replaceChildren(...RUN_STEPS.filter(([id]) => id !== 'wait' || view.state === 'waiting' && view.wait.kind === 'onshape' || view.waits).map(([id, text]) => {
    const place = order.indexOf(id);
    let state = place < now ? 'done' : place === now ? 'now' : 'later';
    if (id === 'wait') state = view.state === 'waiting' ? 'now' : now > 2 ? 'done' : 'later';
    let what = text;
    if (id === 'wait' && view.waits) what += ' (' + plural(view.waits, 'time') + (finished ? '' : ' so far') + ')';
    if (id === 'check' && view.check) {
      if (state === 'done') what += ' (' + checkResult(view.check) + ')';
      else if (state === 'now') what += ' (' + view.check.n + ' of ' + view.check.total + ' tabs)';
    }
    // Interrupted by a wait or a new sign-in: begun, but not what happens now.
    if (view.state === 'waiting' && place === now) state = 'begun';
    if (view.state === 'sign_in' && id !== 'wait') state = id === 'sign_in' ? 'now' : place < now ? 'done' : place === now ? 'begun' : 'later';
    if ((view.state === 'paused' || view.state === 'stopped') && place === now) state = 'begun';
    const row = runNode('li', state);
    row.append(runNode('span', 'mark', { done: '✓', now: '●', begun: '◐', later: '○' }[state]), runNode('span', 'what', what), runNode('span', 'when', { done: 'done', now: 'now', begun: view.state === 'paused' || view.state === 'stopped' ? view.state : 'goes on after', later: 'later' }[state]));
    return row;
  }));

  const documents = view.documents || [];
  const failed = documents.filter(d => d.state === 'failed');
  $('r-failures').hidden = !failed.length;
  $('r-failures-title').textContent = plural(failed.length, 'document') + ' not saved completely';
  $('r-failure-list').replaceChildren(...failed.map(d => {
    const row = runNode('li');
    row.append(runNode('b', '', d.name), runNode('span', '', d.reason || 'The reason is not known.'));
    return row;
  }));
  $('r-all').hidden = !documents.length;
  $('r-all-title').textContent = 'All documents (' + (at ? at.total : documents.length) + ')';
  const words = { saved: ['✓', 'saved'], now: ['●', 'now'], later: ['○', 'later'], failed: ['!', 'not complete'], skipped: ['–', 'already saved'] };
  $('r-list').replaceChildren(...documents.map(d => {
    const row = runNode('li', d.state);
    row.append(runNode('span', 'mark', words[d.state][0]), runNode('span', 'what', d.name), runNode('span', 'when', words[d.state][1]));
    return row;
  }));
  $('r-folder').textContent = view.folder || '';
  $('r-folder-row').hidden = !ended;
  $('r-leave').hidden = ended;
  $('r-speed').hidden = ended;
}

// The window's own export. The last snapshot, whether the person paused, and what the end was.
let runView = null;
let runPaused = false;
let runPausedAt = 0;
// What the app does at this moment, reported last.
let runNow = null;

function setPaused(paused) {
  if (paused && !runPaused) runPausedAt = restoring ? 0 : Date.now();
  runPaused = paused;
}

// The last snapshot as it is shown.
function shownRun() {
  if (!runView) return null;
  const shown = { ...runView, folder: runFolder, pausedAt: runPausedAt };
  // A pause wins over a wait: that is what the person chose last.
  if (runPaused && (shown.state === 'running' || shown.state === 'waiting')) shown.state = 'paused';
  return shown;
}

function showRun() {
  const shown = shownRun();
  if (!shown) return;
  if ($('o-view').hidden) {
    $('o-view').hidden = false;
    $('o-run').hidden = true;
    $('r-speed-slot').appendChild($('o-live'));
    renderRun(shown);
    renderSeconds();
    // The button that had the focus is gone.
    if (!$('onshape').hidden) $('r-headline').focus();
    return;
  }
  renderRun(shown);
  renderSeconds();
}

function endOfRun(state, message) {
  if (!runView) return;
  runPaused = false;
  // Failed documents are part of a finished export; anything else that ended early can go on.
  if (runView.state !== 'finished') runView = { ...runView, state: 'stopped', wait: null, message: state === 'canceled' ? '' : message };
  else if (state === 'failed') runView = { ...runView, message };
  showRun();
  if (!$('onshape').hidden) $('r-headline').focus();
}

// Twice a second, so that no second is left out.
setInterval(() => renderSeconds(), 500);

$('r-pause').addEventListener('click', async () => {
  if (runView && runView.state === 'stopped') { if (lastRequest) startOnshape(lastRequest); return; }
  const paused = !runPaused;
  setPaused(paused);
  showRun();
  try {
    await invoke('onshape_pause', { paused });
  } catch (e) {
    setPaused(!paused);
    showRun();
    $('r-pause-hint').textContent = 'That did not work. ' + (e?.message || String(e));
  }
});
$('r-stop').addEventListener('click', async () => {
  $('r-stop').disabled = true;
  try { await invoke('onshape_stop'); } catch (e) {
    $('r-stop').disabled = false;
    $('r-stop-hint').textContent = 'That did not work. ' + (e?.message || String(e));
  }
});
$('r-open').addEventListener('click', () => invoke('open_folder', { path: runFolder || $('o-folder').value }));
$('r-browser').addEventListener('click', async () => {
  const hint = $('r-browser-hint');
  let shown = false;
  try { shown = await invoke('onshape_show_browser'); } catch (_) {}
  hint.hidden = shown;
  hint.textContent = shown ? '' : 'The window is not open yet. CAD Lifeboat opens it within a minute.';
});
$('r-again').addEventListener('click', () => { if (lastRequest) startOnshape(lastRequest); });
$('r-more').addEventListener('click', () => {
  $('o-view').hidden = true;
  $('o-again').click();
});

// An export that was running when the app or the computer went down goes on by itself.
// Right after a login, the drive with the folder may not be there yet: then again every minute.
async function resumeUnfinished(tries = 60) {
  if (onshapeRunning) return;
  const { paused, ...request } = await invoke('onshape_unfinished') || {};
  if (!Array.isArray(request.links) || onshapeRunning) return;
  $('o-links').value = request.links.join('\n');
  $('o-all').checked = !!request.allDocuments;
  $('o-workspaces').checked = !!request.allWorkspaces;
  updateScope();
  $('o-folder').value = request.outputDir;
  show('onshape');
  await startOnshape(request);
  if (paused && onshapeRunning) {
    setPaused(true);
    await invoke('onshape_pause', { paused: true });
  }
  if (!onshapeRunning && !runView && tries > 1) setTimeout(() => resumeUnfinished(tries - 1).catch(() => {}), 60000);
}
eventsReady.then(() => resumeUnfinished()).catch(() => {});
