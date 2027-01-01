// The page of a running Onshape export: what the plan is, where it is, how long it takes, what it is doing now, and the controls.
// renderRun(view) draws one snapshot; it keeps no state of its own except what the person opened.
const RUN_STEPS = [
  ['sign_in', 'Sign in to Onshape'],
  ['count', 'Find your documents'],
  ['shapes', 'Save the shapes, drawings, and files'],
  ['save', 'Save the documents'],
  ['wait', 'Wait for Onshape'],
  ['check', 'Check the saved files'],
  ['done', 'Done'],
];

function plural(n, word) { return n + ' ' + word + (n === 1 ? '' : 's'); }

// The time left in two short rows that read as one sentence, in the same place before and after there is a number.
// It comes from the run's own speed. Never a number before there is enough to go on.
function timeRows(view) {
  if (!view.eta) return ['Time left: shown after', view.eta_after_break || view.shapes ? 'Onshape’s first break' : 'the first ' + (view.eta_after || 25) + ' documents'];
  return [leftWords(view.eta), view.eta.rough ? 'This is a rough guess for now' : view.eta.mostly_waiting ? 'Most of it is waiting for Onshape' : ''];
}

function shapeRows(shapes, total) {
  if (!shapes.done) return shapes.eta ? [leftWords(shapes.eta), ''] : ['Time left: shown after', 'the first 10 shapes'];
  return shapes.saved === total ? ['All shapes are saved', ''] : ['Missing shapes are tried', 'again with the history'];
}

function leftWords(eta) { return 'Time left: a' + range(eta).slice(1); }

function range(eta) {
  // One unit for both ends, chosen by the longer one.
  const { low_hours: from, high_hours: to } = eta;
  const [unit, size, step] = to < 1.5 ? ['minute', 1 / 60, 5] : to < 36 ? ['hour', 1, 1] : ['day', 24, 1];
  const low = Math.max(step, Math.floor(from / size / step) * step);
  const high = Math.max(step, Math.ceil(to / size / step) * step);
  const text = low >= high ? plural(high, unit) : low + ' to ' + plural(high, unit);
  return 'About ' + text;
}

// "3:40 PM", with the day when it is not today.
function waitUntil(iso, weekday = 'long') {
  const at = new Date(iso);
  if (isNaN(at)) return iso;
  const time = at.toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });
  return at.toDateString() === new Date().toDateString() ? time : at.toLocaleDateString([], { weekday }) + (weekday === 'long' ? ', ' : ' ') + time;
}

// What the check of the saved files found, for the end.
function checkResult(check) {
  return check.not_right ? check.not_right + ' of ' + plural(check.files, 'file') + ' not right' : 'all right';
}

// A count of several days says since when.
function sinceDay(time, now = Date.now()) {
  return time && new Date(time).toDateString() !== new Date(now).toDateString() ? ' since ' + new Date(time).toLocaleDateString([], { month: 'long', day: 'numeric' }) : '';
}

// Onshape's limits: [what it is for, what it lets the app do before it needs a break].
const LIMITS = {
  features: ['Features', n => 'read the features of about ' + n + ' Part Studios'],
  featurescript: ['Faces and edges', n => 'read the faces and edges of about ' + n + ' Part Studios'],
  body_details: ['Part details', n => 'read the details of about ' + n + ' parts'],
  sketches: ['Sketches', n => 'read the sketches of about ' + n + ' Part Studios'],
  step: ['STEP files', n => 'make about ' + n + ' STEP files'],
  assembly: ['Assemblies', n => 'read about ' + n + ' assemblies'],
  drawing: ['Drawings', n => 'make about ' + n + ' drawing files'],
  other: ['Everything else', n => 'read about ' + n + ' other things'],
};
const limitOf = kind => LIMITS[kind] || LIMITS.other;
const limitName = kind => limitOf(kind)[0].replace(/^(?!STEP)./, c => c.toLowerCase());

// The time when these hours are over. They count from when they were worked out, so a page that is drawn again names the same day.
function whenOver(view, eta, now) { return new Date(Math.max(now, (view.eta_at || now) + eta.high_hours * 3600000)); }

// How many files come in a day, and when everything is there, for an export of days.
function dayWords(view, now = Date.now()) {
  const limits = view.limits || [], ends = view.eta && view.eta.high_hours > 36 ? whenOver(view, view.eta, now) : null;
  // Shapes and assemblies have one number together. 90 were measured, while the account's own is not known.
  const step = view.shapes && !view.shapes.done && limits.find(l => l.kind === 'step' && (l.used_up || l.per_day));
  if (step && ends) {
    // Both have a number of their own a day, and the slower one decides. 100 histories were measured.
    // `a_day` is what the app really asks for: it stops before Onshape’s own number.
    const features = limits.find(l => l.kind === 'features');
    const histories = features?.learned_seconds && !features.per_day ? '' : ' and about ' + (features?.a_day || 100) + ' histories';
    const slower = view.shapes.eta && view.shapes.eta.high_hours >= view.eta.high_hours ? 'shapes' : 'histories';
    return ' CAD Lifeboat saves about ' + (step.a_day || 90) + ' shapes' + histories + ' a day, because Onshape gives out only so many. The ' + slower + ' take longest, so this will take about ' + plural(Math.max(1, Math.ceil((ends - now) / 86400000)), 'day') + ', until around ' + ends.toLocaleDateString([], { month: 'long', day: 'numeric' }) + '.';
  }
  const known = limits.filter(l => l.per_day && !(l.kind === 'assembly' && limits.some(s => s.kind === 'step' && s.per_day))).map(l => 'about ' + l.per_day + ' ' + limitName(l.kind));
  const allows = known.length ? ' Onshape allows ' + known.join(' and ') + ' a day, and CAD Lifeboat stops at nine tenths of that.' : '';
  return allows + (ends ? (view.eta.rough ? ' As a rough guess, everything is saved around ' : ' Everything should be saved around ') + ends.toLocaleDateString([], { month: 'long', day: 'numeric' }) + '.' : '');
}

// In an export of days: first when every document has something, then when everything is there.
function planDates(view, now = Date.now()) {
  const { each_document: each, eta } = view;
  if (!each || view.state === 'finished' || view.state === 'stopped') return '';
  const day = time => whenOver(view, time, now).toLocaleDateString([], { month: 'long', day: 'numeric' });
  // On the last day, the end of these hours is a time by which it is done, not a day around which.
  const today = whenOver(view, each, now).toDateString() === new Date(now).toDateString();
  const first = each.high_hours > 24 ? 'around ' + day(each) : today ? 'by the end of today' : 'by ' + day(each);
  const text = each.rough || eta?.rough ? 'As a rough guess: ' + first : first[0].toUpperCase() + first.slice(1);
  return text + ', every document has at least one shape and one history.' + (eta ? ' Everything is saved around ' + day(eta) + '.' : '');
}

// Which limit a wait is for, and only what was measured about it.
function limitWords(view) {
  const limit = (view.limits || []).find(l => l.waiting);
  // The number that Onshape tells for some kinds is that of a minute.
  if (limit?.used_up) return limit.per_day ? dayWords(view).trim() : 'Onshape allows only so many ' + limitName(limit.kind) + ' a day, and today’s are used up.';
  if (!limit || !limit.highest) return view.wait.per_round ? 'Onshape allows about ' + view.wait.per_round + ' tabs at a time, then it needs a break.' : 'Onshape needs a break before it gives out more.';
  const hours = limit.learned_seconds / 3600;
  const longest = !limit.learned_seconds ? '' : hours > 1.5 ? ' of up to ' + plural(Math.ceil(hours), 'hour') : ' of up to ' + plural(Math.max(5, Math.ceil(hours * 12) * 5), 'minute');
  return 'Onshape lets CAD Lifeboat ' + limitOf(limit.kind)[1](limit.highest) + ', then it needs a break' + longest + '.';
}

// What Onshape gives out no more for now: the time of the next STEP files, and whether the histories need a break.
function closedNow(view, now = Date.now()) {
  const limits = view.limits || [];
  const steps = limits.find(l => l.kind === 'step' && l.used_up && l.back_at > now);
  return { steps: view.shapes && !view.shapes.done && steps ? steps.back_at : null, histories: limits.some(l => HISTORY_LIMITS.includes(l.kind) && limitToday(l, now).waiting) };
}

// Beside a limit that is used up: what goes on all the same.
function stillSaved(view, now = Date.now()) {
  const closed = closedNow(view, now);
  if (view.state !== 'running' || view.step !== 'save' || !closed.steps && !closed.histories) return '';
  const drawings = !(view.limits || []).some(l => l.kind === 'drawing' && l.waiting);
  return 'Still saved meanwhile: ' + listed([!closed.steps && 'shapes', !closed.histories && 'histories', drawings && 'drawings', 'files'].filter(Boolean)) + '.';
}

const HISTORY_LIMITS = ['features', 'featurescript', 'body_details', 'sketches'];

// A number that Onshape gave on an earlier day is not today’s, also when the page stood open meanwhile.
function limitToday(limit, now) {
  if (!(limit.known_until <= now) || limit.used_up) return limit;
  return { ...limit, left: undefined, waiting: false, made: limit.made == null ? undefined : 0 };
}

function renderLimits(limits, view, now = Date.now()) {
  // Onshape counts assemblies and STEP files together, so one row is enough for both.
  const steps = limits.some(l => l.kind === 'step' && l.made != null);
  const known = limits.filter(l => l.kind !== 'assembly' || !steps).map(l => limitToday(l, now));
  const nextTry = view.state === 'waiting' && view.wait.kind === 'onshape' && !isNaN(new Date(view.wait.until || NaN)) ? view.wait.until : null;
  const waitingFor = known.filter(l => l.waiting).length;
  const usedUp = l => l.waiting || l.used_up || l.left === 0;
  const share = l => usedUp(l) ? 0 : l.made != null ? (l.made_of ? 1 - l.made / l.made_of : 0) : l.left == null ? 0 : l.highest ? l.left / l.highest : 1;
  // Always in the same order and one line each, so that no row changes its place while the numbers fall.
  const place = l => Object.keys(LIMITS).indexOf(LIMITS[l.kind] ? l.kind : 'other');
  known.sort((a, b) => place(a) - place(b));
  $('r-limits').hidden = view.state === 'finished' || view.state === 'stopped';
  $('r-limits-none').hidden = !!known.length;
  $('r-limit-list').replaceChildren(...known.map(l => {
    const empty = usedUp(l), unknown = !empty && l.left == null && l.made == null;
    const row = runNode('li', empty ? 'empty' : '');
    // The next try at the top and the time here are the same one.
    const next = l.waiting && nextTry && (!l.back_at || waitingFor === 1) ? waitUntil(nextTry, 'short') : '';
    const back = l.back_at > now ? waitUntil(l.back_at, 'short') : '';
    const much = unknown ? 'not known yet' : !empty && l.made != null ? (l.made_of ? 'about ' + (l.made_of - l.made) + ' of ' + l.made_of + ' left today' : l.made + ' made today') : !empty ? l.left + (l.highest ? ' of ' + l.highest : '') + ' left' : 'used up, ' + (next ? 'next try ' + next : back ? 'back ' + back : l.back_at ? 'back any minute' : 'back later');
    row.append(runNode('span', 'one', limitOf(l.kind)[0]), runNode('span', 'much', much));
    const why = unknown ? '. Onshape tells it with the next answer of this kind' : !empty && l.made != null ? (l.made_of ? ', ' + l.made + ' made' : '') + (l.kind === 'step' ? '. Assemblies count here too' : '') : '';
    row.title = limitOf(l.kind)[0] + ': ' + much + why + (empty && !next && !l.back_at ? '; not known when yet' : !empty && back ? '; more at about ' + back : '');
    const meter = runNode('span', 'meter'), fill = runNode('span');
    meter.setAttribute('aria-hidden', 'true');
    fill.style.width = Math.round(100 * share(l)) + '%';
    meter.append(fill);
    row.append(meter);
    return row;
  }));
  const later = view.shapes && !view.shapes.done && known.some(l => HISTORY_LIMITS.includes(l.kind) && !usedUp(l) && l.left == null);
  setText('r-limits-still', stillSaved(view, now) || (later ? 'Not known yet: checked when the histories start.' : ''));
}

// The headline with what is happening and the reason.
function runWords(view) {
  const total = view.document ? view.document.total : 0;
  // Folders that did not open, and tabs that are not saved, are said with the end.
  const check = view.check;
  const checked = check && check.files ? ' Saved files: ' + checkResult(check) + (check.not_right ? '; those were saved once more.' : '.') : '';
  // After the first round, a wait costs no shape any more.
  const safe = view.shapes?.done && view.shapes.saved === total ? ' The shapes are safe already.' : '';
  const leftOut = checked + notOpenedText(onshapeListed) + (onshapeSummary?.notSaved ? ' Not saved: ' + onshapeSummary.notSaved + '.' : '') + (onshapeSummary?.empty ? ' ' + onshapeSummary.empty + '.' : '') + (onshapeSummary?.sameShape ? ' ' + onshapeSummary.sameShape + '.' : '') + (onshapeSummary?.linked ? ' ' + onshapeSummary.linked + '.' : '') + (onshapeSummary?.configurations ? ' ' + onshapeSummary.configurations : '');
  const saved = onshapeSummary ? onshapeSummary.saved + onshapeSummary.skipped : 0;
  // Tabs of a kind that cannot be saved count too: the text after this names them.
  const others = onshapeSummary?.notSavedTabs || 0;
  const tabs = saved ? ' Saved: ' + (others ? saved + ' of ' : '') + plural(saved + others, 'tab') + '.' : '';
  switch (view.state) {
    case 'sign_in':
      if (view.step === 'sign_in' && !['not_taken', 'elsewhere'].includes(view.sign_in_note)) return ['Please sign in to Onshape', !$('o-sign-in').checked ? 'Sign in in the browser window that CAD Lifeboat opened. The export goes on by itself when you have.' : 'Sign in once in the browser window that CAD Lifeboat opened. When it asks to save the password, choose Save. CAD Lifeboat can then sign in again by itself when Onshape signs you out, so a long export doesn’t stop. The password stays in that browser, and CAD Lifeboat never reads it.'];
      if (view.other_account) return ['Another account is signed in', 'This export began with another Onshape account. Sign out in the browser window that CAD Lifeboat opened, and sign in with the one you used at the start. The export then goes on by itself. Everything saved so far stays.'];
      return ['Sign in to Onshape again', 'The export waits here and loses nothing. ' + (SIGN_IN_NOTES[view.sign_in_note] || 'Onshape has ended your sign-in, as it does about once a day. Sign in again in the browser window that CAD Lifeboat opened.') + ' Everything saved so far stays. The export then goes on by itself.'];
    case 'paused':
      return ['Paused', 'Nothing new starts until you choose Resume. Everything saved so far stays. After a long pause, Onshape may ask you to sign in again.'];
    case 'waiting':
      if (view.wait.kind === 'held') return [view.wait.reason || 'Paused by another program on this computer', 'Nothing is wrong: everything saved so far stays. The export goes on by itself after this pause.'];
      if (view.wait.kind === 'disk_gone') return ['The backup folder cannot be reached', 'CAD Lifeboat saves into ' + (view.folder ? '“' + folderName(view.folder) + '”' : 'a folder') + '. It is not there now, or it does not answer. Everything saved so far stays in it. If it is on another disk or a network, connect that again. If it was moved, move it back. The export then goes on by itself.'];
      if (view.wait.kind === 'disk_full') return ['Free some space to go on', 'The disk with your backup is full. Everything saved so far stays. Delete or move files you do not need, so that at least 512 MB are free, or more for very large files. The export then goes on by itself.'];
      if (view.wait.kind === 'disk_unwritable') return ['Your backup folder takes no files', 'The folder is there, but nothing can be saved into it. Everything saved so far stays. Check that the disk is not locked, and that you may save files there. The export then goes on by itself.'];
      if (view.wait.kind === 'network') return ['Waiting for the internet', 'Onshape cannot be reached right now. CAD Lifeboat keeps trying and goes on by itself.'];
      if (view.wait.kind === 'list') return ['Waiting for your list of documents', 'Onshape did not send the list of your documents. CAD Lifeboat tries again and goes on by itself.'];
      if (view.wait.kind === 'refused') return ['Waiting before the next try', 'Onshape refuses one tab after another the same way. CAD Lifeboat tries again in an hour, and goes on by itself.'];
      return ['Waiting for Onshape', limitWords(view) + (view.limits?.some(l => l.waiting && l.used_up && l.per_day) ? '' : dayWords(view)) + safe + ' The export goes on by itself.'];
    case 'stopped':
      return ['Stopped: ' + (view.saved + view.skipped) + ' of ' + plural(total, 'document') + ' saved', (view.message || 'Everything saved so far is in the folder.') + (view.shapes ? ' Shapes: ' + view.shapes.saved + ' of ' + total + ' saved.' : '') + ' Choose Resume to go on where it stopped.'];
    case 'finished':
      if (view.failed) return [view.saved + view.skipped + ' of ' + plural(total, 'document') + ' saved', plural(view.failed, 'document') + ' could not be saved completely. The reasons are in the list below; “Try again” tries only those.' + leftOut];
      if (view.message) return ['Not everything was saved', view.message];
      if (!total) return ['Nothing to save', onshapeListed ? listedText(onshapeListed) : 'No documents were found.'];
      if (view.documents?.some(d => d.end_mark)) {
        const partly = view.documents.filter(d => d.end_mark).length;
        return ['Saved, but the STEP files of ' + plural(partly, 'document') + ' stop early', 'The end mark in Onshape stands before the last step there, and Onshape’s STEP files go only as far as the mark. The saved histories have the finished shape. The list below names each one and says what to do.' + tabs + leftOut];
      }
      return [total === 1 ? 'The document is saved' : 'All ' + total + ' documents saved', 'You can open the folder now.' + tabs + leftOut];
    default:
      if (view.step === 'sign_in') return ['Opening Onshape', 'CAD Lifeboat opens its own browser window. The first time, you sign in to Onshape there.' + ($('o-sign-in').checked ? ' When the browser asks to save the password, choose Save.' : '')];
      if (view.step === 'check') return ['Checking the saved files', 'CAD Lifeboat looks at every file it saved, on your computer only. A missing or damaged file is saved once more.'];
      if (view.step === 'count') return ['Finding your documents', 'CAD Lifeboat reads the list of your documents, to know how much there is to save.'];
      if (view.shapes) {
        const slow = 'Onshape allows only so many of them at a time, so a large account takes days. Onshape ends your sign-in about once a day.';
        if (view.shapes.done) return ['Saving the histories', (safe || ' Shapes that are missing are tried again now.').trim() + ' Now come the histories: ' + slow + dayWords(view) + ' CAD Lifeboat goes on by itself.'];
        const closed = closedNow(view);
        const used = 'Today’s STEP files are used up. The next ones come at about ' + waitUntil(closed.steps);
        if (closed.steps && closed.histories) return ['Saving the rest meanwhile', used + '. The histories need a break, too. Until then, CAD Lifeboat goes through your documents and saves what does not have to wait.' + dayWords(view)];
        if (closed.steps) return ['Saving the histories meanwhile', used + ', and until then CAD Lifeboat saves the histories and the rest.' + dayWords(view)];
        return ['Saving the shapes first', 'Shapes, drawings, and files come first, so they are safe soon. The histories follow: ' + slow + dayWords(view)];
      }
      return ['Saving your documents', 'CAD Lifeboat goes on by itself, also when Onshape needs a break.'];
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
  const drawing = now.name || view.part?.name ? 'the drawing ' + (now.name || view.part.name) : 'a drawing';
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
    // A drawing's further formats follow later, without a part of their own to name.
    case 'make_drawing': return ['a file of ' + drawing, true];
    case 'load_drawing': return ['Downloading a file of ' + drawing];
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
  if (!now) {
    const name = view.part?.name || view.document?.name;
    return view.step === 'sign_in' ? 'Opening the browser window' : view.step === 'save' && name ? 'Saving ' + name : 'Getting ready';
  }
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

// What it does, in one of a few words that stay the same: "Opening", "Saving", "Checking", or "Waiting".
// Why the export did not sign in again by itself.
const SIGN_IN_NOTES = {
  not_saved: 'The browser has no saved password for Onshape yet. Sign in in the browser window that CAD Lifeboat opened, and choose Save when it asks. The next time works by itself.',
  not_taken: 'Onshape did not take the saved password, or asks for something more, so CAD Lifeboat won’t try it again. Sign in in the browser window that CAD Lifeboat opened.',
  elsewhere: 'Your account signs in through a page other than Onshape’s own, so CAD Lifeboat leaves it to you. Sign in in the browser window that CAD Lifeboat opened.',
};
const STEP_WORDS = { sign_in: 'Checking', connect: 'Checking', list: 'Opening', document: 'Opening', tabs: 'Opening', make_step: 'Waiting', make_assembly: 'Waiting', make_drawing: 'Waiting' };
const WAITS_FOR = { onshape: 'Onshape', refused: 'Onshape', network: 'The internet', list: 'Your list of documents', held: 'Another program', disk_gone: 'Your backup disk', disk_full: 'Free space on the disk', disk_unwritable: 'Your backup folder' };

// "0:45", "12:05", "1:02:03": as wide from one second to the next.
function clockSpan(ms) {
  const s = Math.max(0, Math.floor(ms / 1000)), two = n => String(n).padStart(2, '0');
  return (s >= 3600 ? Math.floor(s / 3600) + ':' + two(Math.floor(s % 3600 / 60)) : Math.floor(s / 60)) + ':' + two(s % 60);
}

// The section "Right now" as rows that are always there: `what` (which design), `step` with the time `since` then,
// and `more` with its number. An empty value leaves its row empty.
function rightRows(view, now, at) {
  const row = (what, step, since = null, more = '', number = '') => ({ what, step, since, more, number });
  const wait = view.wait;
  if (view.state === 'waiting') {
    const until = wait.until ? new Date(wait.until).getTime() : NaN, held = wait.kind === 'held';
    const next = !isNaN(until) ? [(held ? 'Goes on at ' : 'Next try at ') + waitUntil(wait.until), clockSpan(until - at)]
      : held ? ['Goes on after that program', ''] : ['Next try', 'within 1 min'];
    return row(WAITS_FOR[wait.kind] || 'Onshape', 'Waiting', wait.since, ...next);
  }
  if (view.state === 'sign_in') {
    const asked = (view.history || []).find(h => h.what === 'sign_in_needed' || h.what === 'signed_in');
    return row('Your sign-in to Onshape', 'Waiting', asked?.what === 'sign_in_needed' ? asked.at : null);
  }
  const busy = now && !now.answered && !now.retry_at;
  if (view.state === 'paused' && !busy) return row('Paused by you', 'Waiting', view.pausedAt || null);
  if (view.step === 'check') return row('The saved files', 'Checking', null, 'Tab', view.check ? view.check.n + ' of ' + view.check.total : '');
  const document = view.document?.name;
  if (!now) return view.step === 'save' && document ? row(document, 'Saving', null, 'Received') : row(view.step === 'sign_in' ? 'Onshape' : 'Your documents', 'Opening');
  const what = ['document', 'tabs'].includes(now.doing) && now.name || (now.doing === 'list' ? '' : document) || (['sign_in', 'connect'].includes(now.doing) ? 'Onshape' : 'Your documents');
  const tries = now.attempts > now.attempt ? 'Try ' + (now.attempt + 1) + ' of ' + now.attempts : 'Last try';
  if (now.retry_at) return row(what, 'No connection', null, tries, 'in ' + clockSpan(now.retry_at - at + 999));
  const heard = Math.max(now.heard || 0, now.since || 0);
  if (!now.answered && heard && at - heard >= SILENT) return row(what, 'No answer', heard, now.gives_up ? tries : '', now.gives_up ? (now.attempts > now.attempt ? 'in ' : 'ends in ') + clockSpan(now.gives_up - at + 999) : '');
  const step = STEP_WORDS[now.doing] || 'Saving';
  if (now.doing === 'list') return row(what, step, now.since, 'Found', now.found != null ? String(now.found) : '');
  return row(what, step, now.since, step === 'Saving' ? 'Received' : '', step === 'Saving' && now.bytes ? size(now.bytes) : '');
}

// Keeps the rows calm. New rows are taken at most once a second, and only when they have lasted a second.
// A design that is over sooner is left out; when one short design follows the other, the page names one every three seconds.
const CALM = 1000, HURRY = 3000;
let calm = null;
function calmRows(rows, state, at) {
  const same = (a, b) => a.what === b.what && a.step === b.step;
  const start = rows.since || at;
  const show = (shown, since) => Object.assign(calm, { shown, since: shown.since == null ? null : since, named: at });
  if (!calm || calm.state !== state || at < calm.painted) {
    // Something else altogether, such as a pause: at once.
    calm = { state, next: rows, seen: at, start, painted: at };
    return show(rows, start);
  }
  if (!same(calm.next, rows)) { calm.seen = at; calm.start = start; }
  calm.next = rows;
  if (at - calm.painted < CALM) return calm;
  calm.painted = at;
  // The next file of the same design goes on counting; the silence after an answer counts anew.
  if (same(calm.shown, rows)) show(rows, calm.since == null || rows.step === 'No answer' ? start : calm.since);
  else if (at - calm.seen >= CALM) show(rows, calm.start);
  else if (at - calm.named >= HURRY && calm.shown.what !== rows.what) show({ ...calm.shown, what: rows.what, number: '' }, calm.start);
  return calm;
}

function setTime(id, note, rows) { setText(id, rows[0]); setText(note, rows[1]); }

function setText(id, text) { if ($(id).textContent !== text) $(id).textContent = text; }

// One line that never wraps. What does not fit is left out in the middle, because the end of a name often matters.
function cutInto(node, text) {
  const letters = Array.from(text);
  // Names written from right to left are cut at their end by the browser.
  const tail = letters.length > 14 && !/[\u0590-\u08ff]/.test(text) ? Math.min(8, Math.floor(letters.length / 3)) : 0;
  node.replaceChildren(runNode('span', 'cut-head', letters.slice(0, letters.length - tail).join('')), runNode('span', 'cut-tail', letters.slice(letters.length - tail).join('')));
  node.title = text;
  return node;
}

const cutShown = new Map();
function setCut(id, text) {
  if (cutShown.get(id) === text) return;
  cutShown.set(id, text);
  cutInto($(id), text);
}

function agoWords(ms) {
  const minutes = Math.floor(ms / 60000);
  return minutes < 1 ? 'just now' : minutes < 60 ? minutes + ' min ago' : minutes < 2880 ? Math.floor(minutes / 60) + ' h ago' : Math.floor(minutes / 1440) + ' days ago';
}

// Everything that counts. Runs by itself, so the page is right even when a download hangs.
function renderSeconds(at = Date.now()) {
  const view = shownRun();
  if (!view) return;
  fitList(); // The window may have changed its size.
  const ended = view.state === 'finished' || view.state === 'stopped';
  $('r-rows').hidden = ended;
  if (ended) { calm = null; return; }
  const before = calm?.painted;
  const { shown, since, painted } = calmRows(rightRows(view, runNow, at), view.state + '/' + view.step + '/' + (view.wait?.kind || ''), at);
  if (painted === before && at !== painted) return;
  setCut('r-doing', shown.what);
  setText('r-step', shown.step);
  setText('r-time-so-far', since == null ? '' : clockSpan(at - since));
  setText('r-more-name', shown.more);
  setText('r-more-number', shown.number);
  // The whole sentence, for who wants to know more.
  $('r-step-row').title = rightNow(view, runNow, at);
  if (view.step === 'count') setCut('r-document', foundWords(view));
  const last = view.last_saved;
  setCut('r-last', last ? last.name : '');
  setText('r-last-when', last ? agoWords(at - last.at) : '');
}

// Whether it waits for the disk or the folder it saves into.
const diskWait = view => view.state === 'waiting' && !!view.wait?.kind?.startsWith('disk_');

// One row of "What happened": [mark, text, more].
function historyWords(entry) {
  const name = entry.name || 'a tab';
  const took = entry.seconds ? ', ' + span(entry.seconds) : '';
  const waited = { onshape: 'for Onshape', network: 'for the internet', list: 'for your list of documents', refused: 'after Onshape refused several tabs', held: 'for another program on this computer', sign_in: 'for your sign-in', disk_gone: 'for your backup disk', disk_full: 'for free space', disk_unwritable: 'for a folder that takes files' };
  switch (entry.what) {
    case 'saved': return ['✓', 'Saved ' + name];
    case 'shape': return ['✓', 'Saved the shape of ' + name];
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

let historyShown = '';
function renderHistory(entries) {
  $('r-nothing').hidden = !!entries.length;
  $('r-history').hidden = !entries.length;
  const newest = entries.slice(0, 20);
  // Only when something happened, so that a person who reads further down is not moved.
  const key = JSON.stringify(newest);
  if (key === historyShown) return;
  historyShown = key;
  const list = $('r-history'), below = list.scrollHeight - list.scrollTop, moved = list.scrollTop > 0;
  list.replaceChildren(...newest.map(entry => {
    const [mark, text, more] = historyWords(entry);
    const row = runNode('li', entry.what === 'failed' ? 'failed' : mark === '✓' ? 'saved' : '');
    // One line each, so that a new entry moves the others by one line and no more. The reason stands in the list of documents, too.
    const what = cutInto(runNode('span', 'what cut'), text);
    if (more) {
      what.title += ': ' + more;
      what.append(runNode('span', 'unseen', ': ' + more));
    }
    row.append(runNode('span', 'mark', mark), what, runNode('span', 'when', waitUntil(entry.at, 'short')));
    return row;
  }));
  if (moved) list.scrollTop = list.scrollHeight - below;
}

// How many documents the search has found.
function foundWords(view) {
  const found = runNow?.found ?? view.document?.total;
  return found ? plural(found, 'document') + ' found so far' : 'Looking for your documents';
}

const TAB_KINDS = { part_studio: 'Part Studio', assembly: 'assembly', drawing: 'drawing', feature_studio: 'Feature Studio', variable_studio: 'Variable Studio', file: 'file' };
const STATES = { saved: ['✓', 'saved'], now: ['●', 'now'], later: ['○', 'later'], shape: ['◐', 'shape saved'], failed: ['!', 'not complete'], skipped: ['–', 'already saved'], partly: ['◐', 'STEP in part'] };

// Rows are changed in place: with 1,000 documents only the few that changed are touched.
function updateRows(list, rows, items, build) {
  const same = rows.length === items.length;
  if (!same) rows.length = 0;
  items.forEach((item, i) => {
    const key = [item.state, item.name, item.reason, item.kind, item.word].join('\n');
    if (rows[i]?.key === key) return;
    const [mark, state] = STATES[item.state] || STATES.later;
    const row = rows[i]?.row || runNode('li');
    row.className = item.state;
    const what = runNode('span', 'what');
    what.append(cutInto(runNode('span', 'cut'), item.name || ''));
    if (item.reason) what.append(runNode('span', '', item.reason));
    row.replaceChildren(runNode('span', 'mark', mark), what, build(item, state));
    rows[i] = { key, row, state: item.state };
  });
  if (!same) list.replaceChildren(...rows.map(r => r.row));
}

let tabRows = [], tabShown = null;
function renderTabs(tabs) {
  $('r-tabs').hidden = !tabs.length;
  updateRows($('r-tabs'), tabRows, tabs.map(t => t.shape && t.state === 'later' ? { ...t, state: 'shape' } : t), (tab, state) => {
    const kind = runNode('span', 'when', TAB_KINDS[tab.kind] || '');
    // The mark alone says nothing to a screen reader.
    kind.append(runNode('span', 'unseen', ', ' + state));
    return kind;
  });
  const now = tabRows.find(r => r.state === 'now')?.row;
  if (now && now !== tabShown) $('r-tabs').scrollTop = now.offsetTop - now.offsetHeight;
  tabShown = now;
}

// The list of all documents. It follows the current one until the person scrolls away from it.
let listRows = [], listFilter = null, listFollows = true, listTop = 0;
function currentRow() { return listRows.find(r => r.state === 'now')?.row; }

function followList() {
  const list = $('r-list'), row = currentRow();
  if (listFollows && row && !row.hidden) {
    // Two rows before it, or fewer when there is room for only two or three.
    const before = Math.max(0, Math.min(2, Math.floor(list.clientHeight / row.offsetHeight) - 1));
    list.scrollTop = row.offsetTop - before * row.offsetHeight;
    listTop = list.scrollTop;
  }
  $('r-follow').hidden = listFollows || !row || !!row.hidden;
}

// As many whole rows as there is room for: the last one is never cut through.
let listRoom = '';
function fitList() {
  const list = $('r-list'), first = listRows.find(r => !r.row.hidden)?.row;
  const room = [$('r-all').clientHeight, list.offsetTop, listRows.length, first?.offsetHeight].join('/');
  if (!first?.offsetHeight || room === listRoom) return;
  list.style.maxHeight = '';
  const height = list.clientHeight;
  if (list.scrollHeight > height) list.style.maxHeight = Math.max(1, Math.floor(height / first.offsetHeight)) * first.offsetHeight + 'px';
  listRoom = [$('r-all').clientHeight, list.offsetTop, listRows.length, first.offsetHeight].join('/');
}

function renderList(view) {
  const documents = view.documents || [];
  const failed = documents.filter(d => d.state === 'failed').length;
  // At the end, what is missing comes first.
  const only = failed && (listFilter || (view.state === 'finished' ? 'failed' : 'all')) === 'failed';
  // Nothing happens to the current one in these.
  const word = { waiting: 'waiting', paused: 'paused', stopped: 'stopped here', sign_in: 'waiting' }[view.state];
  $('r-empty').hidden = !!documents.length;
  $('r-list').hidden = !documents.length;
  $('r-filter').hidden = !failed;
  setText('r-all-title', only ? 'Not saved completely' : 'All documents');
  setText('r-show-all', 'All ' + documents.length);
  setText('r-show-failed', 'Not complete: ' + failed);
  $('r-show-all').setAttribute('aria-pressed', String(!only));
  $('r-show-failed').setAttribute('aria-pressed', String(!!only));
  updateRows($('r-list'), listRows, documents.map(d => d.end_mark && (d.state === 'saved' || d.state === 'skipped') ? { ...d, state: 'partly', reason: d.end_mark } : d.state === 'failed' && !d.reason ? { ...d, reason: 'The reason is not known.' } : d.state === 'now' && word ? { ...d, word } : d), (d, state) => runNode('span', 'when', d.word || state));
  for (const r of listRows) {
    const hide = !!only && r.state !== 'failed';
    if (r.row.hidden !== hide) r.row.hidden = hide;
  }
  fitList();
  followList();
}

$('r-list').addEventListener('scroll', () => {
  const list = $('r-list'), row = currentRow();
  // Our own scrolling lands exactly where we put it; everything else is the person.
  if (!row || row.hidden || Math.abs(list.scrollTop - listTop) < 2) return;
  listTop = list.scrollTop;
  listFollows = row.offsetTop + row.offsetHeight > list.scrollTop && row.offsetTop < list.scrollTop + list.clientHeight;
  $('r-follow').hidden = listFollows;
});
$('r-follow').addEventListener('click', () => { listFollows = true; followList(); $('r-list').focus(); });
for (const [id, filter] of [['r-show-all', 'all'], ['r-show-failed', 'failed']]) {
  $(id).addEventListener('click', () => { listFilter = filter; const view = shownRun(); if (view) renderList(view); });
}
// The two small panels at the bottom close with Escape, or with a click elsewhere.
for (const id of ['r-leave-more', 'r-speed']) {
  $(id).addEventListener('keydown', e => {
    if (e.key !== 'Escape' || !$(id).open) return;
    e.preventDefault();
    $(id).open = false;
    $(id).querySelector('summary').focus();
  });
}
document.addEventListener('click', e => {
  for (const id of ['r-leave-more', 'r-speed']) if ($(id).open && !$(id).contains(e.target)) $(id).open = false;
});

function renderRun(view) {
  const [headline, why] = runWords(view);
  const finished = view.state === 'finished';
  const ended = finished || view.state === 'stopped';
  const signIn = view.state === 'sign_in';
  const failed = (view.documents || []).some(d => d.state === 'failed') || view.failed > 0;
  $('r-now').className = 'r-now is-' + view.state + (finished && (view.failed || view.message || view.documents?.some(d => d.end_mark)) ? ' some-failed' : '');
  setText('r-headline', headline);
  setText('r-why', why);
  $('r-why').title = why;

  const goesOn = view.state === 'paused' || view.state === 'stopped';
  $('r-pause').hidden = finished || signIn;
  setText('r-pause', goesOn ? 'Resume' : 'Pause');
  $('r-pause-hint').hidden = $('r-pause').hidden;
  setText('r-pause-hint', goesOn ? 'Resume goes on where it stopped.' : 'Pause acts at once. The browser stays open.');
  $('r-stop').hidden = ended;
  $('r-stop-hint').hidden = ended;
  $('r-again').hidden = !(finished && failed);
  $('r-again-hint').hidden = $('r-again').hidden;
  $('r-open').className = finished && !failed ? 'calm' : '';
  $('r-more').hidden = !ended;
  $('r-browser').hidden = !signIn;
  $('r-overview').hidden = !ended || !view.folder || overviewFolder !== view.folder;
  // One thing to do: sign in.
  $('r-open').hidden = signIn;
  if (!signIn) $('r-browser-hint').hidden = true;
  renderHistory(view.history || []);
  renderLimits(ended ? [] : view.limits || [], view);

  const at = view.document;
  const counting = view.step === 'count';
  const total = at ? at.total : 0;
  $('r-where').hidden = finished || !counting && !total;
  $('r-counts').hidden = counting || !total;
  $('r-counts-title').hidden = $('r-counts').hidden;
  const checking = view.step === 'check' && view.check;
  // Before the first tab is saved there is no current document.
  const current = !counting && view.step !== 'check' && at && at.n;
  $('r-document-n').textContent = current && at.name ? 'Document ' + at.n + ' of ' + total : '';
  setCut('r-document', counting ? foundWords(view) : current ? at.name || 'Document ' + at.n + ' of ' + total : plural(total, 'document'));
  const tabs = current && !finished && view.tabs || [];
  setCut('r-part', checking ? 'Checking tab ' + view.check.n + ' of ' + view.check.total : current && view.part ? 'Tab ' + view.part.n + ' of ' + view.part.total + (tabs.length ? '' : ': ' + view.part.name) : '');
  renderTabs(tabs);
  // The bar moves only by what is saved, and shows nothing while the documents are still being looked for.
  const saved = view.saved + view.skipped;
  $('r-all').querySelector('.progress').hidden = counting || view.step === 'sign_in' || !total;
  const shapes = !ended && view.shapes;
  // Both are shown while there are two rounds, and 100% only when nothing is missing.
  const percent = n => (n >= total ? 100 : Math.min(99, Math.round(100 * n / total))) + '%';
  $('r-all').classList.toggle('two', !!shapes);
  $('r-all-history').hidden = !shapes || $('r-all').querySelector('.progress').hidden;
  if (total && shapes) {
    setProgress($('r-all'), shapes.saved, total, 'Shapes ' + percent(shapes.saved));
    setProgress($('r-all-history'), saved, total, 'Histories ' + percent(saved));
  } else if (total) setProgress($('r-all'), saved, total, percent(saved) + ' saved');
  // One document can take days, so its tabs are counted.
  const oneOf = total === 1 && at.n && view.part?.total ? 'Tab ' + view.part.n + ' of ' + view.part.total : '';
  // Only the round at work is at that tab.
  const count = (n, atWork) => atWork && oneOf && !n ? oneOf : n + ' of ' + plural(total, 'document');
  setText('r-saved', count(saved, !shapes || shapes.done));
  setText('r-saved-name', shapes ? 'History' : oneOf && !saved ? 'Working on' : 'Complete');
  setText('r-failed', String(view.failed));
  $('r-failed-row').className = view.failed ? 'bad' : '';
  $('r-shapes-row').hidden = !shapes;
  $('r-history-time').hidden = $('r-history-note').hidden = !shapes || view.step === 'check';
  if (shapes) {
    setText('r-shapes', count(shapes.saved, !shapes.done));
    setTime('r-shapes-time', 'r-shapes-note', shapeRows(shapes, total));
    setTime('r-history-time', 'r-history-note', timeRows(view));
  }
  $('r-time').hidden = ended || shapes || view.step === 'check';
  setTime('r-time-left', 'r-time-note', timeRows(view));

  const order = ['sign_in', 'count', 'shapes', 'save', 'check', 'done'];
  const now = finished ? order.length : order.indexOf(view.step === 'save' && view.shapes && !view.shapes.done ? 'shapes' : view.step);
  // While no STEP file comes, the histories are saved, or have begun.
  const closed = closedNow(view);
  const meanwhile = view.state === 'running' && view.step === 'save' && closed.steps;
  $('r-plan').replaceChildren(...RUN_STEPS.filter(([id]) => id === 'shapes' ? view.shapes : id !== 'wait' || !finished || view.waits).map(([id, text]) => {
    const place = order.indexOf(id);
    let state = place < now ? 'done' : place === now ? 'now' : 'later';
    if (id === 'wait') state = view.state === 'waiting' && !diskWait(view) ? 'now' : now > order.indexOf('save') ? 'done' : 'later';
    let what = id === 'save' && view.shapes ? 'Save the histories' : text;
    // There from the start, so that the first wait moves nothing.
    if (id === 'wait' && view.waits) what += ', ' + view.waits + '×' + sinceDay(view.waits_since);
    if (id === 'check' && view.check) {
      // How far it is stands under "Right now".
      if (state === 'done') what += ' (' + checkResult(view.check) + ')';
    }
    if (meanwhile && id === 'save') state = !closed.histories ? 'now' : saved ? 'begun' : 'later';
    if (meanwhile && id === 'shapes' && !closed.histories) state = 'begun';
    // Interrupted by a wait or a new sign-in: begun, but not what happens now.
    if (view.state === 'waiting' && place === now) state = 'begun';
    if (view.state === 'sign_in' && id !== 'wait') state = id === 'sign_in' ? 'now' : place < now ? 'done' : place === now ? 'begun' : 'later';
    if ((view.state === 'paused' || view.state === 'stopped') && place === now) state = 'begun';
    const row = runNode('li', state);
    row.append(runNode('span', 'mark', { done: '✓', now: '●', begun: '◐', later: '○' }[state]), runNode('span', 'what', what), runNode('span', 'when', { done: 'done', now: 'now', begun: view.state === 'paused' || view.state === 'stopped' ? view.state : 'goes on after', later: id === 'wait' ? 'if needed' : 'later' }[state]));
    return row;
  }));

  const dates = planDates(view);
  setText('r-plan-dates', dates);
  $('r-plan-dates').hidden = !dates;

  renderList(view);
  setText('r-folder', plainFolder(view.folder || ''));
  $('r-folder-row').hidden = !ended;
  $('r-foot').hidden = ended;
  // Nobody should leave while the export needs them.
  $('r-leave').hidden = signIn;
  setText('r-leave-line', diskWait(view) ? 'The export goes on by itself when the disk is ready.' : view.state === 'paused' ? 'You can lock the screen or leave. The export stays paused.' : 'You can lock the screen or leave. The export goes on by itself.');
}

// The window's own export. The last snapshot, whether the person paused, and what the end was.
let runView = null;
let runPaused = false;
let runPausedAt = 0;
// What the app does at this moment, reported last.
let runNow = null;
// The folder that has a page listing what was exported.
let overviewFolder = null;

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

// A new snapshot of the same work is drawn at most once a second; anything else at once.
let runDrawn = 0, runLate = false;
function takeView(view, at = Date.now()) {
  const kind = v => v && [v.state, v.step, v.wait?.kind, v.wait?.until].join('/');
  const same = kind(runView) === kind(view) && !$('o-view').hidden;
  runView = view;
  if (same && at - runDrawn >= 0 && at - runDrawn < CALM) runLate = true;
  else showRun(at);
}

function showRun(at = Date.now()) {
  const shown = shownRun();
  if (!shown) return;
  runDrawn = at;
  runLate = false;
  if ($('o-view').hidden) {
    $('o-view').hidden = false;
    $('o-run').hidden = true;
    $('r-speed-slot').appendChild($('o-live'));
    layoutPage();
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
  clearTimeout(stopSlow);
  if (!runView) return;
  runPaused = false;
  // Failed documents are part of a finished export; anything else that ended early can go on.
  if (runView.state !== 'finished') runView = { ...runView, state: 'stopped', wait: null, message: state === 'canceled' ? '' : message };
  else if (state === 'failed') runView = { ...runView, message };
  showRun();
  if (!$('onshape').hidden) $('r-headline').focus();
  findOverview(runFolder);
}

// The page is written before the export ends, so it is looked for only now.
async function findOverview(path) {
  let found = false;
  try { found = await invoke('has_overview', { path }); } catch (_) {}
  if (found !== true) return;
  overviewFolder = path;
  showRun();
}

// The start page of Onshape: the form, and the band above it.
function showStart(on) {
  $('o-form').hidden = $('o-band').hidden = !on;
  layoutPage();
}

// Only this page and the start page are wide.
function layoutPage() {
  $('page').classList.toggle('start-page', !$('onshape').hidden && !$('o-form').hidden);
  $('page').classList.toggle('run-page', !$('onshape').hidden && !$('o-view').hidden || !$('fusion').hidden && fusionViewShown());
  // A hidden list forgets where it was.
  followList();
}

// Twice a second, so that no second is left out.
setInterval(() => { if (runLate && Date.now() - runDrawn >= CALM) showRun(); else renderSeconds(); }, 500);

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
    $('r-pause-hint').textContent = (paused ? 'Pausing' : 'Resuming') + ' did not work. ' + (e?.message || String(e));
  }
});
// A folder that stops answering in the middle of a file can hold up Stop. Closing the app always works.
let stopSlow = 0;
function resetStop() {
  clearTimeout(stopSlow);
  $('r-stop').disabled = false;
  $('r-stop-hint').textContent = 'Stop ends this export. What’s saved stays.';
}
$('r-stop').addEventListener('click', async () => {
  $('r-stop').disabled = true;
  $('r-stop-hint').textContent = 'Stopping…';
  clearTimeout(stopSlow);
  stopSlow = setTimeout(() => {
    $('r-stop-hint').textContent = 'Stopping takes longer than usual. The folder it saves into may not be answering. You can also close CAD Lifeboat: what’s saved stays, and an unfinished export goes on when you open it again.';
  }, 10000);
  try { await stopOnshape(); } catch (e) {
    clearTimeout(stopSlow);
    $('r-stop').disabled = false;
    $('r-stop-hint').textContent = 'Stopping did not work. ' + (e?.message || String(e));
  }
});
$('r-open').addEventListener('click', () => invoke('open_folder', { path: runFolder || $('o-folder').value }));
$('r-overview').addEventListener('click', async () => {
  const hint = $('r-overview-hint');
  hint.hidden = true;
  try { await invoke('open_overview', { path: overviewFolder }); } catch (e) {
    hint.hidden = false;
    hint.textContent = 'The overview did not open. ' + (e?.message || String(e));
  }
});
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
  layoutPage();
  $('o-again').click();
});

// An export that was running when the app or the computer went down goes on by itself.
// Right after a login, the drive with the folder may not be there yet: then again every minute.
let resumeGeneration = 0;
async function resumeUnfinished(tries = 60, generation = resumeGeneration) {
  if (onshapeRunning || generation !== resumeGeneration) return;
  const { paused, away, ...request } = await invoke('onshape_unfinished') || {};
  if (!Array.isArray(request.links) || onshapeRunning || generation !== resumeGeneration) return;
  const again = left => setTimeout(() => resumeUnfinished(left, generation).catch(() => {}), 60000);
  // For as long as it takes. The page says so already: what the person does there stays.
  if (away && tries < 60) { again(tries); return; }
  $('o-links').value = request.links.join('\n');
  $('o-all').checked = !!request.allDocuments;
  $('o-workspaces').checked = !!request.allWorkspaces;
  foldersChosen = request.folders === true || request.folders === false;
  if (foldersChosen) $('o-folders').checked = request.folders;
  $('o-company').checked = !!request.companyDocuments;
  $('o-linked').checked = !!request.linkedDocuments;
  $('o-address').value = [request.address].join(''); // Empty when there is none.
  const versions = request.versions;
  $('o-versions').value = versions || '';
  const formats = request.drawingFormats;
  $('o-drawing-formats').value = formats || 'pdf';
  $('o-configurations').checked = !!request.configurations;
  const shapes = request.shapeFormats;
  $('o-shape-formats').value = shapes || 'step';
  showBasics(request);
  updateScope();
  $('o-folder').value = request.outputDir;
  updateFolderText();
  if (tries === 60) show('onshape');
  showFolders();
  // No folder, or an empty one where the disk belongs: nothing may be saved into it.
  if (away) message($('o-message'), 'What your unfinished export saved is not in its folder now. If the folder is on another disk or a network, connect that again. The export goes on by itself when the folder is back.', true);
  else await startOnshape(request, false, true);
  if (paused && onshapeRunning) {
    setPaused(true);
    await invoke('onshape_pause', { paused: true });
  }
  if (!onshapeRunning && !runView && tries > 1 && generation === resumeGeneration) again(tries - 1);
}
eventsReady.then(() => resumeUnfinished()).catch(() => {});
