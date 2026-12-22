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

// The headline, and what is happening and why.
function runWords(view) {
  const until = view.wait && view.wait.until ? waitUntil(view.wait.until) : '';
  const total = view.document ? view.document.total : 0;
  switch (view.state) {
    case 'sign_in':
      return ['Please sign in to Onshape', 'Onshape has ended your sign-in. Sign in again in the browser window that CAD Lifeboat opened. The export then goes on by itself.'];
    case 'paused':
      return ['Paused', 'Nothing is being saved now. Choose Resume when you want to go on. Your sign-in stays, and so does everything saved so far.'];
    case 'waiting':
      if (view.wait.kind === 'network') return ['Waiting for the internet', 'There is no connection to Onshape right now. CAD Lifeboat tries again every minute and goes on by itself.'];
      return ['Waiting for Onshape until about ' + until, 'Onshape allows about ' + plural(view.wait.per_round || 100, 'Part Studio') + ' at a time, then it needs a break. The export goes on by itself; you can leave.'];
    case 'finished':
      return view.failed
        ? [view.saved + view.skipped + ' of ' + plural(total, 'document') + ' saved', plural(view.failed, 'document') + ' could not be saved completely. The reasons are below; “Try again” tries only those.']
        : ['All ' + plural(total, 'document') + ' saved', 'Every saved file was checked. You can open the folder now.'];
    default:
      if (view.step === 'check') return ['Checking the saved files', 'CAD Lifeboat opens every file once to make sure that it is complete.'];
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

function renderRun(view) {
  const [headline, why] = runWords(view);
  const finished = view.state === 'finished';
  const box = $('r-now');
  box.className = 'r-now is-' + view.state + (finished && view.failed ? ' some-failed' : '');
  $('r-headline').textContent = headline;
  $('r-why').textContent = why;

  const pause = $('r-pause');
  pause.hidden = finished || view.state === 'sign_in';
  pause.parentNode.hidden = pause.hidden;
  pause.textContent = view.state === 'paused' ? 'Resume' : 'Pause';
  $('r-pause-hint').hidden = pause.hidden;
  $('r-pause-hint').textContent = view.state === 'paused' ? 'Goes on where it stopped.' : 'Pauses at once. The browser stays open.';
  $('r-stop').hidden = finished;
  $('r-stop').parentNode.hidden = finished;
  $('r-stop-hint').hidden = finished;
  $('r-open').className = finished ? 'primary' : '';

  const at = view.document;
  $('r-where').hidden = !at || !at.total;
  if (at && at.total) {
    const done = view.saved + view.skipped + view.failed;
    $('r-document').textContent = finished ? plural(at.total, 'document') : 'Document ' + at.n + ' of ' + at.total + (at.name ? ': ' + at.name : '');
    $('r-part').textContent = !finished && view.part ? 'Part Studio ' + view.part.n + ' of ' + view.part.total + ': ' + view.part.name : '';
    $('r-part').hidden = finished || !view.part;
    setProgress($('r-where'), done, at.total, Math.floor(100 * done / at.total) + '%');
    for (const [id, value] of [['r-saved', view.saved], ['r-left', at.total - done], ['r-skipped', view.skipped], ['r-failed', view.failed]]) $(id).textContent = String(value);
    $('r-failed').parentNode.className = view.failed ? 'bad' : '';
  }
  $('r-time').hidden = finished;
  $('r-time-left').textContent = timeLeft(view);

  const order = ['sign_in', 'count', 'save', 'check', 'done'];
  const now = finished ? order.length : order.indexOf(view.step);
  $('r-plan').replaceChildren(...RUN_STEPS.filter(([id]) => id !== 'wait' || view.state === 'waiting' && view.wait.kind === 'onshape' || view.waits).map(([id, text]) => {
    const place = order.indexOf(id);
    let state = place < now ? 'done' : place === now ? 'now' : 'later';
    if (id === 'wait') state = view.state === 'waiting' ? 'now' : now > 2 ? 'done' : 'later';
    // Interrupted by a wait or a new sign-in: begun, but not what happens now.
    if (view.state === 'waiting' && place === now) state = 'begun';
    if (view.state === 'sign_in' && id !== 'wait') state = id === 'sign_in' ? 'now' : place < now ? 'done' : place === now ? 'begun' : 'later';
    if (view.state === 'paused' && place === now) state = 'begun';
    const row = runNode('li', state);
    row.append(runNode('span', 'mark', { done: '✓', now: '●', begun: '◐', later: '○' }[state]), runNode('span', 'what', text + (id === 'wait' && view.waits ? ' (' + plural(view.waits, 'time') + (finished ? '' : ' so far') + ')' : '')), runNode('span', 'when', { done: 'done', now: 'now', begun: view.state === 'paused' ? 'paused' : 'goes on after', later: 'later' }[state]));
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
  $('r-folder-row').hidden = !finished;
  $('r-leave').hidden = finished;
  $('r-speed').hidden = finished;
}
