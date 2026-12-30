// The page of a running Fusion export: the same view as run.js, with only what Fusion reports.
// The add-in says whether it exports. A job file says how far an export is that a program asked for;
// for the button in Fusion, newer add-ins say it in `agent.progress`.
// Only an export started here gets a Stop button (fusion-export.js).

// The export this page watches, or null when the setup page shows.
let fusionSeen = null;

function fusionViewShown() { return !!fusionSeen; }

function fusionViewClose() {
  fusionSeen = null;
  $('f-view').hidden = true;
  $('fusion-main').hidden = false;
}

function fusionNote(seen, mark, text, at) {
  seen.history.unshift({ mark, text, at });
  seen.history.length = Math.min(seen.history.length, 20);
}

// Rows are built again only when they changed, so that a person reading them is not moved.
function fusionRows(id, items, build) {
  const list = $(id), key = JSON.stringify(items);
  if (list.shownRows === key) return;
  list.shownRows = key;
  list.replaceChildren(...items.map(build));
}

// How fast the export went lately. An export that goes on passes by the saved items quickly at its start, so only the last minutes count.
const PACE_OVER = 600000;
function fusionPaceSeen(seen, now) {
  const done = fusionCount(seen.job?.done), marks = seen.paces ||= [];
  if (done === '?') return;
  if (marks.length && done < marks.at(-1).done) marks.length = 0;
  if (!marks.length || done > marks.at(-1).done) marks.push({ at: now, done });
  // The last mark before those minutes stays: it says how many were done when they began.
  while (marks.length > 1 && marks[1].at <= now - PACE_OVER) marks.shift();
}

function fusionPace(seen, now) {
  const marks = seen.paces || [];
  if (!marks.length) return '';
  const minutes = Math.min(PACE_OVER, now - marks[0].at) / 60000, items = marks.at(-1).done - marks[0].done;
  if (minutes < 3 || items < 3) return '';
  const rate = Math.round(items / minutes);
  return 'Lately about ' + (rate >= 2 ? plural(rate, 'item') + ' a minute' : plural(Math.round(items / minutes * 60), 'item') + ' an hour');
}

// Whether an export ended with everything saved.
function fusionClean(result) {
  return result?.state === 'done' && !result.stopped_code && !(result.counts?.failed > 0);
}

// Takes what app.js read last. `now` is for tests.
function fusionRun(now = Date.now()) {
  if ($('fusion').hidden) return;
  const agent = fusionAgent;
  const on = agent?.state === 'running';
  // The add-in's file is being rewritten: nothing is known this time.
  if (on && !agent.busy && !agent.version) return;
  // An export started here shows from the click on, before Fusion says that it is busy.
  const busy = on && agent.busy ? agent.busy : fusionMine ? 'job' : null;
  // An export without a job file. It is there, maybe empty, whenever the add-in reports such exports.
  const reported = on && agent.busy && fusionRecord(agent.progress) ? agent.progress : null;
  // Progress files belong to jobs from other programs, not to the button in Fusion.
  let job = busy === 'job' && fusionJob && !(now - Date.parse(fusionJob.updated) > 86400000) ? fusionJob : null;
  // While Fusion says nothing about a job, another program's progress is a leftover.
  if (job && !job.mine && fusionMine && !(on && agent.busy)) job = null;
  if (reported) job = reported;
  let seen = fusionSeen;
  const started = !!busy && (!seen || seen.ended || !!(job?.started && seen.job?.started && job.started !== seen.job.started));
  if (started) {
    seen = fusionSeen = { since: now, busy, job: null, call: '', failed: 0, ended: false, lost: false, result: null, failures: null, history: [] };
    fusionNote(seen, '●', fusionMine?.waiting && !job ? 'You started an export' : 'Fusion is exporting', now);
  }
  if (!seen) return;
  if (busy) {
    seen.busy = busy;
    // The counts of an export from the button do not belong to the one that comes after it.
    if (seen.reported && !reported) { seen.job = null; seen.failed = 0; seen.paces = []; }
    seen.reported = !!reported;
    seen.job = job || seen.job;
    fusionPaceSeen(seen, now);
    seen.mine = busy === 'job' && (seen.job ? !!seen.job.mine : !!fusionMine);
    seen.waiting = seen.mine && !!fusionMine?.waiting && !job;
    seen.stopping = seen.mine && !!fusionMine?.stopping;
    const failed = fusionCount(seen.job?.failed);
    if (failed !== '?' && failed > seen.failed) {
      fusionNote(seen, '!', plural(failed - seen.failed, 'item') + ' could not be saved', now);
      seen.failed = failed;
    }
    const call = fusionCalls[agent.fusion_call?.kind] || '';
    if (call && call !== seen.call) fusionNote(seen, '◷', 'Fusion has been ' + call + ' for a long time', now);
    seen.call = call;
  } else if (!seen.ended) {
    seen.ended = true;
    seen.lost = !on;
    seen.at = now;
    fusionNote(seen, on ? '●' : '!', on ? 'The export is no longer running' : 'Fusion stopped answering', now);
  }
  // The last result may be from an older export: only one that ended after this one began counts.
  // An export started here can end before it reports any progress: then count from when it
  // was first seen. An export that the add-in reported itself never has a result here.
  const began = seen.reported ? NaN : seen.job?.started ? Date.parse(seen.job.started) : seen.mine ? seen.since - 2000 : NaN;
  if (seen.ended && !seen.result && fusionResult && Date.parse(fusionResult.finished) >= began) {
    seen.result = fusionResult;
    seen.lost = false;
    if (fusionOutcome(seen.result)[0]) fusionNote(seen, fusionClean(seen.result) ? '✓' : '!', fusionOutcome(seen.result)[0], now);
    if (seen.result.counts?.failed > 0) fusionReadFailures(seen);
  }
  const opened = $('f-view').hidden || started;
  $('fusion-main').hidden = true;
  $('f-view').hidden = false;
  layoutPage();
  const before = $('fv-headline').textContent;
  renderFusionView(now);
  // A new view, or an end: the button that had the focus may be gone.
  if (opened || seen.ended && before !== $('fv-headline').textContent) $('fv-headline').focus();
}

async function fusionReadFailures(seen) {
  let failures;
  try { failures = await invoke('fusion_failures'); } catch (_) { return; }
  if (seen !== fusionSeen || !failures || failures.finished !== seen.result.finished) return;
  seen.failures = failures;
  renderFusionView();
}

// [headline, the reason or the next thing to do]
function fusionWords(seen, now) {
  if (!seen.ended) {
    const updated = Date.parse(seen.job?.updated);
    const slow = now - updated >= 300000 ? ' No news for a while. Fusion may be busy with one large design. Wait for it to finish.' : '';
    if (seen.waiting) {
      return ['Waiting for Fusion to start the export', seen.stopping ? 'Stopping.'
        : 'Fusion takes it within a few seconds. If nothing happens, check that the add-in is switched on in Fusion.'];
    }
    return ['Fusion is exporting', (seen.mine
      ? seen.stopping ? 'Stopping after this design. Saved files stay.'
        : 'You started this export here. You cannot use Fusion until it ends, and Fusion must stay signed in.'
      : seen.busy === 'job'
      ? 'Another program on this computer asked Fusion for this export.'
      : 'You started this export in Fusion. Its progress window there shows how far it is.') + slow];
  }
  const outcome = seen.result ? fusionOutcome(seen.result) : [];
  if (outcome.length) return outcome;
  if (seen.lost) return ['Fusion stopped answering', 'Fusion was closed, or the add-in was switched off. Saved files stay. Open Fusion and export again to carry on.'];
  return ['Fusion is no longer exporting', 'Fusion did not report here how this export ended. Look at its message in Fusion, or at the report in your output folder.'];
}

// Everything that counts, every half second.
function renderFusionSeconds(now = Date.now()) {
  const seen = fusionSeen;
  if (!seen) return;
  const step = seen.job?.step;
  const stepSince = typeof step?.started === 'number' ? step.started * 1000 : NaN;
  const fresh = fusionSteps.has(step?.step) && now >= stepSince && now - stepSince <= 86400000;
  const seconds = fusionAgent?.fusion_call?.seconds;
  let doing = '';
  if (!seen.ended && !seen.waiting) {
    if (fresh) doing = fusionSteps.get(step.step) + ': ' + running(stepSince, now);
    else if (seen.call && fusionNumber(seconds)) doing = 'Fusion has been ' + seen.call + ' for ' + plural(Math.floor(seconds / 60), 'minute');
    else {
      const since = Date.parse(seen.job?.started);
      doing = since <= now ? 'Exporting for ' + running(since, now) : 'Exporting, seen here for ' + running(seen.since, now);
    }
  }
  $('fv-right-now').hidden = !doing;
  setText('fv-doing', doing);
  const left = seen.ended ? '' : fresh && fusionMinutes(step.minutes_left) || fusionMinutes(seen.job?.minutes_left);
  $('fv-next').hidden = !left;
  setText('fv-next', left);
  const updated = Date.parse(seen.job?.updated);
  $('fv-last').hidden = seen.ended || !Number.isFinite(updated);
  if (!$('fv-last').hidden) setText('fv-last', 'Last news from Fusion: ' + span((now - updated) / 1000) + ' ago');
  setText('fv-why', fusionWords(seen, now)[1]);
}

// The counts of a finished export: only what its result holds.
function fusionTotals(counts) {
  const n = key => fusionCount(counts?.[key]) === '?' ? null : counts[key];
  const sum = (a, b) => n(a) == null && n(b) == null ? null : (n(a) || 0) + (n(b) || 0);
  return [['Designs saved', sum('exported', 'up_to_date')], ['Other files saved', sum('files', 'files_up_to_date') || null],
    ['Skipped', n('skipped') || null], ['Not supported', n('unsupported') || null], ['Not saved', n('failed') || null]]
    .filter(([, value]) => value != null);
}

function renderFusionView(now = Date.now()) {
  const seen = fusionSeen;
  if (!seen) return;
  const { ended, result, job } = seen;
  const [headline, why] = fusionWords(seen, now);
  const clean = ended && fusionClean(result);
  $('fv-now').className = 'r-now is-' + (!ended ? 'running' : clean ? 'finished' : 'stopped');
  setText('fv-headline', headline);
  setText('fv-why', why);

  const report = ended && result?.report_available === true;
  $('fv-report').hidden = !report;
  $('fv-folder').hidden = !(ended && result?.folder_available === true);
  $('fv-back').hidden = !ended;
  $('fv-foot').hidden = ended;
  $('fv-stop').hidden = ended || !seen.mine;
  $('fv-stop').disabled = !!seen.stopping;
  setText('fv-stop', seen.waiting ? 'Cancel the export' : 'Stop after this design');
  setText('fv-foot-text', 'You can leave this page' + (seen.mine ? ', close CAD Lifeboat,' : '') + ' or lock the screen. The export runs in Fusion, so keep Fusion open.');
  $('fv-hint').hidden = ended || seen.busy !== 'button';
  setText('fv-hint', 'To stop, use Cancel in Fusion’s progress window.');

  const done = fusionCount(job?.done), total = fusionCount(job?.total);
  const known = done === '?' ? '' : total !== '?' ? done + ' of ' + total + ' items done' : plural(done, 'item') + ' done';
  const count = ended ? '' : known;
  $('fv-count').hidden = !count;
  setText('fv-count', count);
  const pace = count ? fusionPace(seen, now) : '';
  $('fv-pace').hidden = !pace;
  setText('fv-pace', pace);
  $('fv-bar').hidden = !count || !(total > 0);
  if (!$('fv-bar').hidden) setProgress($('fv-bar'), done, total, Math.floor(100 * Math.min(done, total) / total) + '% done');
  const rows = ended ? fusionTotals(result?.counts) : !job || fusionCount(job.failed) === '?' || !job.failed ? [] : [['Not saved', job.failed]];
  $('fv-counts').hidden = !rows.length;
  fusionRows('fv-counts', rows, ([name, value]) => {
    const row = runNode('div', name === 'Not saved' ? 'bad' : '');
    row.append(runNode('dt', '', name), runNode('dd', '', String(value)));
    return row;
  });
  const note = ended ? rows.length ? '' : seen.reported && known ? 'Last news before the end: ' + known + '. This is not the final count.' : 'No counts for this export here.'
    : count ? total !== '?' ? '' : seen.reported ? 'Fusion has not reported a total.' : 'The total is known once Fusion has listed everything.'
      : seen.busy === 'button' && !seen.reported ? 'Fusion shows the counts in its own window. They are not reported here.' : 'No counts yet.';
  $('fv-note').hidden = !note;
  setText('fv-note', note);

  const failures = ended ? seen.failures : null;
  const items = failures?.items || [];
  $('fv-failures-title').hidden = !items.length;
  $('fv-failures').hidden = !items.length;
  fusionRows('fv-failures', items, item => {
    const row = runNode('li', 'failed');
    const what = runNode('span', 'what', item.name);
    what.append(runNode('span', '', item.reason || 'The reason is not known.'));
    row.append(runNode('span', 'mark', '!'), what);
    return row;
  });
  const more = failures && failures.total > items.length
    ? 'The first ' + items.length + ' of ' + failures.total + ' are listed. The report has all of them.'
    : !ended && job?.failed > 0 ? 'The names and reasons are in the report once the export has ended.' : '';
  $('fv-failures-note').hidden = !more;
  setText('fv-failures-note', more);

  fusionRows('fv-history', seen.history, entry => {
    const row = runNode('li', entry.mark === '!' ? 'failed' : entry.mark === '✓' ? 'saved' : '');
    row.append(runNode('span', 'mark', entry.mark), runNode('span', 'what', entry.text), runNode('span', 'when', waitUntil(entry.at)));
    return row;
  });

  const plan = [['Turn the add-in on in Fusion', 'done'], ['Export', !ended ? 'now' : clean ? 'done' : 'begun'], ['Look at the result', ended ? 'now' : 'later']];
  fusionRows('fv-plan', plan, ([text, state]) => {
    const row = runNode('li', state);
    row.append(runNode('span', 'mark', { done: '✓', now: '●', begun: '◐', later: '○' }[state]), runNode('span', 'what', text),
      // The mark alone says nothing to a screen reader.
      runNode('span', 'unseen', { done: 'done', now: 'now', begun: 'not finished', later: 'later' }[state]));
    return row;
  });
  renderFusionSeconds(now);
}

for (const [id, report] of [['fv-report', true], ['fv-folder', false]]) {
  $(id).addEventListener('click', async () => {
    try { await invoke('fusion_open_output', { report }); }
    catch (error) { setText('fv-message', String(error)); }
  });
}
$('fv-copy').addEventListener('click', async () => {
  try {
    const info = await invoke('app_info');
    await navigator.clipboard.writeText(fusionDiagnostics(info, fusionAddinVersion, fusionResult));
    setText('fv-message', 'Troubleshooting details copied.');
  } catch (_) {
    setText('fv-message', 'Could not copy troubleshooting details. Try again.');
  }
});
$('fv-back').addEventListener('click', () => {
  fusionViewClose();
  layoutPage();
  $('fusion').querySelector('h1, h2').focus();
  fusionOpen();
});

setInterval(() => renderFusionSeconds(), 500);
