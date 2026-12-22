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
      return ['Paused', 'Nothing is being saved now. Choose Resume when you want to go on. Your sign-in stays, and so does everything saved so far.'];
    case 'waiting':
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

// "Next try: 3:40 PM, in 12 minutes", counting down, so that a wait looks alive.
function renderNextTry(view, now = Date.now()) {
  const row = $('r-next');
  const until = view.state === 'waiting' && view.wait.until ? new Date(view.wait.until) : null;
  row.hidden = !(view.state === 'waiting');
  if (row.hidden) return;
  if (!until || isNaN(until)) { row.textContent = 'Next try: within a minute'; return; }
  const seconds = Math.max(0, Math.round((until - now) / 1000));
  const hours = Math.floor(seconds / 3600);
  const left = hours ? plural(hours, 'hour') + (hours < 10 && seconds % 3600 >= 60 ? ' ' + plural(Math.floor(seconds % 3600 / 60), 'minute') : '') : seconds >= 100 ? plural(Math.round(seconds / 60), 'minute') : plural(seconds, 'second');
  row.textContent = 'Next try: ' + waitUntil(view.wait.until) + (seconds ? ', in ' + left : ', now');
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
  renderNextTry(view);

  const at = view.document;
  $('r-where').hidden = !at || !at.total;
  if (at && at.total) {
    const done = view.saved + view.skipped + view.failed;
    // Before the first tab is saved there is no current document.
    $('r-document').textContent = finished || view.step === 'check' || !at.n ? plural(at.total, 'document') : 'Document ' + at.n + ' of ' + at.total + (at.name ? ': ' + at.name : '');
    $('r-part').textContent = !finished && view.part ? 'Tab ' + view.part.n + ' of ' + view.part.total + ': ' + view.part.name : '';
    $('r-part').hidden = finished || !view.part;
    setProgress($('r-where'), done, at.total, Math.floor(100 * done / at.total) + '%');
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

function showRun() {
  if (!runView) return;
  const shown = { ...runView, folder: runFolder };
  // A pause wins over a wait: that is what the person chose last.
  if (runPaused && (shown.state === 'running' || shown.state === 'waiting')) shown.state = 'paused';
  if ($('o-view').hidden) {
    $('o-view').hidden = false;
    $('o-run').hidden = true;
    $('r-speed-slot').appendChild($('o-live'));
    renderRun(shown);
    // The button that had the focus is gone.
    if (!$('onshape').hidden) $('r-headline').focus();
    return;
  }
  renderRun(shown);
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

setInterval(() => { if (runView && !runPaused) renderNextTry(runView); }, 1000);

$('r-pause').addEventListener('click', async () => {
  if (runView && runView.state === 'stopped') { if (lastRequest) startOnshape(lastRequest); return; }
  const paused = !runPaused;
  runPaused = paused;
  showRun();
  try {
    await invoke('onshape_pause', { paused });
  } catch (e) {
    runPaused = !paused;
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
    runPaused = true;
    await invoke('onshape_pause', { paused: true });
  }
  if (!onshapeRunning && !runView && tries > 1) setTimeout(() => resumeUnfinished(tries - 1).catch(() => {}), 60000);
}
eventsReady.then(() => resumeUnfinished()).catch(() => {});
