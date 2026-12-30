'use strict';

const tauri = window.__TAURI__;
// Keep command waits visible across navigation, independently of export progress.
const commandLabels = {
  set_zoom: 'Changing zoom', app_info: 'Reading app information',
  fusion_status: 'Checking Fusion installation and updates',
  fusion_job_progress: 'Reading Fusion export progress', fusion_result: 'Reading Fusion export results',
  fusion_install: 'Installing Fusion Bulk Export', fusion_agent: 'Checking Fusion connection',
  fusion_export_start: 'Asking Fusion to export', fusion_export_current: 'Looking for your Fusion export',
  fusion_export_stop: 'Asking Fusion to stop',
  fusion_open_output: 'Opening Fusion output', fusion_failures: 'Reading what was not saved', onshape_available: 'Checking Onshape availability',
  default_folder: 'Finding the output folder', choose_folder: 'Waiting for folder selection', save_folder_problem: 'Checking the folder',
  onshape_start: 'Starting Onshape export', onshape_history: 'Restoring Onshape export history',
  onshape_stop: 'Stopping Onshape export', open_folder: 'Opening the output folder',
  has_overview: 'Looking for the overview', open_overview: 'Opening the overview',
  onshape_pace: 'Changing the export speed', onshape_unfinished: 'Looking for an unfinished export', onshape_forget_unfinished: 'Dismissing the unfinished export',
  onshape_pause: 'Pausing or resuming the export', onshape_show_browser: 'Showing the browser window',
  onshape_forget_sign_in: 'Removing saved Onshape sign-in', onshape_sign_in_again: 'Saving your choice',
  onshape_check_stop: 'Stopping the work on the saved backup',
  backup_on: 'Switching the backup on', backup_off: 'Switching the backup off', backup_now: 'Starting the backup',
  fusion_backup_on: 'Switching the Fusion backup on', fusion_backup_off: 'Switching the Fusion backup off', fusion_backup_answer: 'Passing your answer on', fusion_backup_by_itself: 'Changing the Fusion backup',
};
const commandWaits = new Map();
function renderCommandWaits() {
  const panel = document.getElementById('command-waits');
  // Quick commands (most status polls) never show: only a wait of 2 s or more does.
  const shown = [...commandWaits.values()].filter(wait => wait.shown);
  panel.hidden = shown.length === 0;
  panel.textContent = shown.map(wait => wait.label + '…' + (wait.slow
    ? '\nStill waiting after 60 seconds. ' + wait.guidance : '')).join('\n');
}
async function invoke(cmd, args) {
  let wait = commandWaits.get(cmd);
  if (!wait) {
    wait = { label: commandLabels[cmd], count: 0, slow: false, shown: false,
      guidance: cmd === 'choose_folder'
        ? 'Finish or cancel the folder dialog. If it does not respond, restart CAD Lifeboat.'
        : 'If this does not finish, restart CAD Lifeboat. An export may still be running; check its output before starting again.' };
    commandWaits.set(cmd, wait);
    wait.showTimer = setTimeout(() => { wait.shown = true; renderCommandWaits(); }, 2000);
    wait.timer = setTimeout(() => { wait.slow = true; renderCommandWaits(); }, 60000);
  }
  wait.count++;
  renderCommandWaits();
  try {
    return await tauri.core.invoke(cmd, args);
  } finally {
    if (--wait.count === 0) {
      clearTimeout(wait.timer);
      clearTimeout(wait.showTimer);
      commandWaits.delete(cmd);
    }
    renderCommandWaits();
  }
}
const listen = (name, fn) => tauri.event.listen(name, (e) => fn(e.payload));
const $ = (id) => document.getElementById(id);

// ---------------------------------------------------------------------------------------------
// Screens

let previousScreen = 'fusion';

function show(id) {
  if (id !== 'fusion') fusionViewClose();
  for (const s of document.querySelectorAll('.screen')) s.hidden = s.id !== id;
  layoutPage();
  window.scrollTo(0, 0);
  // Back on Home, focus returns to the button that opened the screen; a new screen starts at its heading.
  if (id === 'home') $('go-' + previousScreen).focus();
  else $(id).querySelector('h1, h2').focus();
  previousScreen = id === 'home' ? previousScreen : id;
  if (id === 'fusion') fusionOpen();
  else fusionStopWatching();
  if (id === 'onshape') onshapeOpen();
  // fusion-backup.js loads later. Its offer is only on the Fusion page.
  if (typeof fusionBackupRefresh === 'function') fusionBackupRefresh();
}

let sessionZoom = 1;
document.addEventListener('keydown', (e) => {
  if (e.metaKey && !e.ctrlKey && !e.altKey && ['=', '+', '-', '0'].includes(e.key)) {
    e.preventDefault();
    sessionZoom = e.key === '0' ? 1 : Math.max(0.5, Math.min(3, Math.round((sessionZoom + (e.key === '-' ? -0.1 : 0.1)) * 10) / 10));
    invoke('set_zoom', { scale: sessionZoom }).catch(console.error);
    return;
  }
  if (e.target?.closest?.('input, textarea, [contenteditable]')) return;
  if (e.key === 'Escape' && !e.defaultPrevented && $('home').hidden) {
    e.preventDefault();
    show('home');
  }
});

$('go-fusion').addEventListener('click', () => show('fusion'));
$('go-onshape').addEventListener('click', () => show('onshape'));
for (const id of ['go-check', 'o-check']) $(id).addEventListener('click', () => show('check'));
for (const b of document.querySelectorAll('[data-back]')) b.addEventListener('click', () => show('home'));

invoke('app_info').then((info) => { $('version').textContent = info.version; });
for (const b of document.querySelectorAll('[data-link]')) b.addEventListener('click', () => invoke('open_link', { url: b.dataset.link }).catch(console.error));
// Asked once per start, straight from tauri: a slow GitHub must not put a waiting line above the page.
Promise.resolve(tauri.core.invoke('newer_version')).then((newer) => {
  if (!newer?.version) return;
  $('newer-text').textContent = `CAD Lifeboat ${newer.version} is out. Install it over this one: your settings and backups stay.`;
  $('newer-open').addEventListener('click', () => invoke('open_link', { url: newer.page }).catch(console.error));
  $('newer').hidden = false;
}).catch(() => {});

function setProgress(root, done, total, text) {
  const bar = root.querySelector('.bar');
  const fill = root.querySelector('.fill');
  bar.setAttribute('role', 'progressbar');
  bar.setAttribute('aria-label', root.id === 'f-progress' ? 'Installation progress' : 'Export progress');
  bar.setAttribute('aria-valuemin', '0');
  bar.setAttribute('aria-valuemax', '100');
  bar.setAttribute('aria-valuetext', text || 'In progress');
  if (total) {
    bar.setAttribute('aria-valuenow', Math.max(0, Math.min(100, Math.round(100 * done / total))));
    bar.hidden = false;
    fill.style.width = Math.min(100, Math.round((100 * done) / total)) + '%';
  } else {
    bar.removeAttribute('aria-valuenow');
    // Without a total nobody knows how far it is, so there is no bar: only the text.
    bar.hidden = true;
    fill.style.width = '0%';
  }
  const progressText = root.querySelector('.progress-text');
  progressText.setAttribute('aria-live', 'polite');
  progressText.setAttribute('aria-atomic', 'true');
  progressText.textContent = text || '';
}

function message(el, text, kind) {
  text = text && text.replace(/\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z/g, value => new Date(value).toLocaleString());
  const isError = kind === true || kind === 'error';
  el.setAttribute('aria-live', isError ? 'assertive' : 'polite');
  el.setAttribute('aria-atomic', 'true');
  el.setAttribute('role', isError ? 'alert' : 'status');
  const announcement = text && isError ? 'Error: ' + text : (text || '');
  if (el.textContent !== announcement) el.textContent = announcement;
  el.classList.toggle('error', kind === true || kind === 'error');
  el.classList.toggle('ok', kind === 'ok');
}

function size(n) {
  if (n < 1048576) return Math.max(1, Math.round(n / 1024)) + ' KB';
  return (n / 1048576).toFixed(n < 10485760 ? 1 : 0) + ' MB';
}

function isBundle(path) {
  return /\.onshape-bundle$/i.test(String(path));
}

function clock(iso) {
  const d = new Date(iso);
  if (isNaN(d)) return iso;
  return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
}

// ---------------------------------------------------------------------------------------------
// Fusion

let fusionWatch = null;
let fusionBusy = false;
let fusionAgent = null;
let fusionReady = false;
// The export started here that has not ended: {waiting, stopping}.
let fusionMine = null;
function fusionReadMine(current) {
  fusionMine = typeof current?.waiting === 'boolean' ? current : null;
}

// At most one highlighted button: what a person most likely wants next. Copy and Back never are.
// When a button that has the focus disappears, the focus moves to the first one still there.
function fusionActions() {
  const next = [$('f-install'), $('f-open-report'), $('f-open-folder'), $('f-start')];
  const actions = [...next, $('f-choose'), $('f-copy-diagnostics'), $('fusion').querySelector('[data-back]')];
  const visible = element => !element.hidden && !element.closest?.('[hidden]');
  const primary = next.find(visible);
  for (const element of next) element.classList.toggle('primary', element === primary);
  if (!$('fusion').hidden && actions.includes(document.activeElement) && !visible(document.activeElement)) {
    actions.find(element => visible(element) && !element.disabled)?.focus();
  }
}

async function fusionOpen() {
  if (fusionBusy) return;
  $('fusion-unsupported').hidden = true;
  $('fusion-main').hidden = false;
  $('f-done').hidden = true;
  $('f-export').hidden = true;
  $('f-progress').hidden = true;
  message($('f-message'), '');
  $('f-installed').textContent = 'Checking…';
  $('f-offer').textContent = 'Checking…';
  $('f-note').hidden = true;
  const button = $('f-install');
  button.disabled = true;
  $('f-steps').hidden = true;
  fusionReady = false;
  fusionAgent = null;
  let status;
  try {
    status = await invoke('fusion_status', { checkOnline: true });
  } catch (e) {
    message($('f-message'), String(e), true);
    return;
  }
  if (!status.supported) {
    $('fusion-unsupported').hidden = false;
    $('fusion-main').hidden = true;
    fusionActions();
    return;
  }
  renderFusionJob(await invoke('fusion_job_progress').catch(() => null));
  renderFusionResult(await invoke('fusion_result').catch(() => null));
  fusionReadMine(await invoke('fusion_export_current').catch(() => null));
  fusionAddinVersion = status.installed?.version;
  $('f-export').hidden = !(status.installed || status.agent.state === 'running');
  fusionStopWatching();
  fusionWatch = setInterval(pollFusion, 3000);
  const inst = status.installed;
  $('f-installed').textContent = inst ? (inst.version ? 'Fusion Bulk Export ' + inst.version : 'Fusion Bulk Export (version unknown)') : 'Not installed. Click Install to get started.';
  const offer = status.offer;
  const where = { latest: 'latest release', older: 'older release', built_in: 'built into CAD Lifeboat' }[offer.source];
  $('f-offer').textContent = offer.version + ' (' + where + ')';
  $('f-note').textContent = offer.note || '';
  $('f-note').hidden = !offer.note;
  const plan = status.plan;
  fusionReady = ['up_to_date', 'installed_is_newer'].includes(plan.action);
  button.hidden = false;
  switch (plan.action) {
    case 'install':
      button.textContent = 'Install';
      button.disabled = false;
      break;
    case 'update':
      button.textContent = 'Update to ' + offer.version;
      button.disabled = false;
      message($('f-message'), 'Fusion Bulk Export ' + offer.version + ' is available. Click Update to install it now.');
      break;
    case 'up_to_date':
      button.hidden = true;
      message($('f-message'), '✓ Fusion has the available version (' + offer.version + ').', 'ok');
      showSteps(status.agent, false);
      break;
    case 'installed_is_newer':
      button.hidden = true;
      message($('f-message'), '✓ Fusion already has a newer version (' + plan.installed + ') than the available copy (' + offer.version + '), so it is kept.', 'ok');
      showSteps(status.agent, false);
      break;
    case 'developer_link':
      button.hidden = true;
      message($('f-message'), 'The add-in in Fusion is linked to a developer\'s copy, so CAD Lifeboat leaves it alone.');
      break;
  }
  renderAgent(status.agent, false);
  if (status.agent.busy && !button.hidden) {
    button.disabled = true;
    message($('f-message'), 'Fusion is exporting right now. Update after the export has finished.');
  }
  fusionActions();
  fusionRun();
}

$('f-install').addEventListener('click', async () => {
  if (fusionBusy) return;
  const button = $('f-install');
  button.disabled = true;
  fusionBusy = true;
  message($('f-message'), '');
  const progress = $('f-progress');
  progress.hidden = false;
  setProgress(progress, 0, 0, 'Starting…');
  let unlisten = () => {};
  try {
    unlisten = await listen('fusion-progress', (p) => {
    if (p.phase === 'download') setProgress(progress, p.done, p.total, 'Downloading ' + size(p.done) + (p.total ? ' of ' + size(p.total) : ''));
    else if (p.phase === 'check') setProgress(progress, 0, 0, 'Checking the download…');
    else setProgress(progress, p.done, p.total, 'Installing file ' + p.done + ' of ' + (p.total || '?'));
    });
    const done = await invoke('fusion_install');
    $('f-note').textContent = '';
    $('f-note').hidden = true;
    $('f-offer').textContent = done.version;
    progress.hidden = true;
    button.hidden = true;
    fusionActions();
    fusionAddinVersion = done.version;
    $('f-export').hidden = false;
    $('f-installed').textContent = 'Fusion Bulk Export ' + done.version;
    const panel = $('f-done');
    panel.textContent = '';
    const head = document.createElement('p');
    head.innerHTML = '<b>Installed Fusion Bulk Export ' + done.version + '.</b>';
    panel.appendChild(head);
    if (done.built_in_instead) {
      const why = document.createElement('p');
      why.textContent = 'CAD Lifeboat could not download the newest version. It installed its included copy. Try again later to update it.';
      panel.appendChild(why);
    }
    if (done.previous) {
      const kept = document.createElement('p');
      kept.textContent = 'CAD Lifeboat saved the previous version in its own folder. Follow the steps below to start the new version.';
      panel.appendChild(kept);
    }
    panel.hidden = false;
    const agent = await invoke('fusion_agent').catch(() => ({ state: 'unknown' }));
    showSteps(agent, done.restart_fusion);
    $('f-steps').scrollIntoView({ behavior: 'smooth', block: 'start' });
  } catch (e) {
    progress.hidden = true;
    message($('f-message'), String(e), true);
    button.disabled = false;
  } finally {
    unlisten();
    fusionBusy = false;
  }
});

function showSteps(agent, restart) {
  $('f-steps').hidden = false;
  $('f-step-open').innerHTML = restart
    ? '<b>Quit Fusion and open it again</b>, so it starts the new version.'
    : 'Open Fusion.';
  renderAgent(agent, restart);
  fusionStopWatching();
  fusionWatch = setInterval(() => pollFusion(restart), 3000);
}

async function pollFusion(restart = false) {
  try { renderAgent(await invoke('fusion_agent'), restart); } catch (_) { /* keep waiting */ }
  // Before the progress and the result: an export that has just ended has its result by then.
  try { fusionReadMine(await invoke('fusion_export_current')); } catch (_) { /* keep waiting */ }
  try { renderFusionJob(await invoke('fusion_job_progress')); } catch (_) { /* keep waiting */ }
  try { renderFusionResult(await invoke('fusion_result')); } catch (_) { /* keep waiting */ }
  fusionRun();
}

// What the add-in writes while it exports.
const fusionSteps = new Map([['references', 'Reading links'], ['link_tree', 'Reading linked designs'],
  ['open', 'Opening'], ['inspect', 'Inspecting the design'], ['f3d', 'Writing the .f3d'],
  ['step', 'Writing the STEP'], ['formats', 'Writing other formats'], ['close', 'Closing'],
  ['thumbnail', 'Saving the thumbnail'],
  // Only for an export started with the button in Fusion:
  ['listing', 'Listing the designs'], ['tool_libraries', 'Saving the tool libraries'], ['f3z', 'Building the .f3z files']]);
const fusionCalls = { open: 'opening a design', export: 'exporting a design', close: 'closing a design',
  listing: 'listing folders', references: 'reading links between designs' };
function fusionMinutes(left) {
  return Number.isInteger(left) && left > 0 ? `Time left: about ${left < 60 ? left + (left === 1 ? ' minute' : ' minutes')
    : Math.floor(left / 60) + ' h ' + String(left % 60).padStart(2, '0') + ' min'}.` : '';
}

let fusionJob = null;
function renderFusionJob(job, now = Date.now()) {
  const panel = $('f-job');
  job = fusionRecord(job) ? job : null;
  fusionJob = job;
  panel.hidden = !job;
  panel.textContent = '';
  if (!job) return;
  // A job Fusion never finished writing (it crashed) keeps "running": not shown after a day.
  if (now - Date.parse(job.updated) > 86400000) { panel.hidden = true; return; }
  const lines = [`${fusionCount(job.done)} of ${fusionCount(job.total)} items done; ${fusionCount(job.failed)} failed.`];
  const step = job.step;
  const elapsed = step && (now / 1000 - step.started);
  if (fusionSteps.has(step?.step) && typeof step.started === 'number' &&
      Number.isFinite(elapsed) && elapsed >= 0 && elapsed <= 86400) {
    const seconds = Math.floor(elapsed);
    lines.push(`${fusionSteps.get(step.step)}, ${seconds < 60 ? seconds + ' s' : Math.floor(seconds / 60) + ' min ' + seconds % 60 + ' s'}.`);
    const left = fusionMinutes(step.minutes_left);
    if (left) lines.push(left);
  }
  const updated = job.updated ? Date.parse(job.updated) : NaN;
  if (Number.isFinite(updated)) {
    const seconds = Math.max(0, Math.floor((now - updated) / 1000));
    lines.push(`Last update ${seconds < 60 ? seconds + ' s' : Math.floor(seconds / 60) + ' min'} ago.`);
    if (seconds >= 300) lines.push('Fusion may be busy with one large design. Wait for it to finish.');
  } else lines.push('Last update time unavailable.');
  panel.textContent = lines.join('\n');
  panel.style.whiteSpace = 'pre-line';
}

function renderAgent(agent, restart) {
  fusionAgent = agent;
  if (agent?.state === 'running' && agent.busy) renderFusionResult(null);
  const call = agent?.state === 'running' ? agent.fusion_call : null;
  const showCall = ['open', 'export', 'close', 'listing', 'references'].includes(call?.kind) &&
    typeof call.seconds === 'number' && Number.isFinite(call.seconds) && call.seconds >= 0;
  $('f-call').hidden = !showCall;
  $('f-call').textContent = showCall
    ? `Fusion has been ${fusionCalls[call.kind]} for ${Math.floor(call.seconds / 60)} minutes. Large designs can take this long.`
    : '';
  const live = $('f-live');
  const on = agent?.state === 'running' && !restart;
  live.classList.toggle('on', on);
  live.classList.toggle('waiting', !on);
  live.querySelector('.live-text').textContent = on
    ? 'The add-in is on in Fusion. To export, click Start export on this page, or open the Utilities tab in Fusion and click Fusion Bulk Export (the orange cube).'
    : 'Waiting for Fusion. Follow the steps above to start the add-in.';
  renderFusionNext(restart);
}

function renderFusionNext(restart = false) {
  const on = fusionAgent?.state === 'running' && !restart;
  const busy = on && !!fusionAgent.busy;
  const terminal = !!(fusionResult?.stopped_code || fusionResult?.reason || fusionResult?.state);
  $('f-setup-title').hidden = on;
  $('f-setup').hidden = on;
  if (fusionReady) $('f-steps').hidden = terminal && !busy;
  if (busy) $('f-live').querySelector('.live-text').textContent = 'Fusion is exporting right now. Wait for the export to finish.';
}

// Only fixed labels and validated numeric values may cross the clipboard boundary.
// OS: 0 unknown, 1 macOS, 2 Windows, 3 Linux.
// Stop: 0 none, 1 memory, 2 account changed, 3 failing, 4 output missing,
// 5 disk full, 6 output unwritable, 7 unknown. Missing measurements use -1.
let fusionAddinVersion;
let fusionResult = null;
function fusionDiagnostics(info, addinVersion, result) {
  const number = value => typeof value === 'number' && Number.isFinite(value) && value >= 0 ? value : -1;
  const version = value => typeof value === 'string' && /^\d+\.\d+\.\d+$/.test(value) ? value : '-1';
  const os = new Map([['macos', 1], ['windows', 2], ['linux', 3]]);
  const stops = new Map([[null, 0], ['memory', 1], ['account_changed', 2],
    ['failing', 3], ['output_missing', 4], ['disk_full', 5], ['output_unwritable', 6]]);
  const lines = ['diagnostics: 1', 'app_version: ' + version(info?.version),
    'addin_version: ' + version(addinVersion), 'os: ' + (os.get(info?.os) ?? 0)];
  for (const key of ['hubs', 'projects', 'files', 'designs', 'unreadable', 'exported',
    'up_to_date', 'files_up_to_date', 'skipped', 'unsupported', 'failed']) {
    lines.push('count_' + key + ': ' + number(result?.counts?.[key]));
  }
  for (const key of ['open', 'step', 'f3d', 'formats', 'close']) {
    lines.push('seconds_per_design_' + key + ': ' + number(result?.seconds_per_step?.[key]));
  }
  lines.push('longest_pause_seconds: ' + number(result?.stall_max_seconds),
    'pauses_over_5s: ' + number(result?.stalls_over_5s),
    'stop_code: ' + (result == null ? -1 : stops.get(result.stopped_code ?? null) ?? 7));
  return lines.join('\n');
}
$('f-copy-diagnostics').addEventListener('click', async () => {
  const button = $('f-copy-diagnostics');
  button.disabled = true;
  try {
    const info = await invoke('app_info');
    await navigator.clipboard.writeText(fusionDiagnostics(info, fusionAddinVersion, fusionResult));
    message($('f-copy-message'), 'Troubleshooting details copied.');
  } catch (_) {
    message($('f-copy-message'), 'Could not copy troubleshooting details. Try again.', 'error');
  } finally {
    button.disabled = false;
  }
});

// Fixed guidance keeps protocol details and account names out of the explanation.
const fusionGuidance = {
  disk_full: ['The export stopped because the disk is full.', 'Free space on the output disk, then export again.'],
  failing: ['The export stopped after several designs failed in a row.', 'Check that Fusion is online and signed in, then export again.'],
  output_missing: ['The output folder is no longer there.', 'Choose another folder, or bring this one back (reconnect its drive if it has one), then export again.'],
  output_unwritable: ['Fusion cannot write to the output folder.', 'Choose a writable output folder, then export again.'],
  output_unusable: ['Fusion cannot create or use the output folder.', 'Choose another output folder, then export again.'],
  memory: ['The export stopped because Fusion is using too much memory.', 'Restart Fusion, then export again to carry on.'],
  account_changed: ['The export stopped to be safe: a design changed in your Fusion account during export.', 'Find the design in the export report, check its version history in Fusion, then export again.'],
  folder_busy: ['Another export is using the output folder.', 'Wait for that export to finish, then export again.'],
  not_signed_in: ['Fusion could not find any account folders to export.', 'Sign in to Fusion, then export again.'],
  interrupted: ['Fusion closed before the export finished.', 'Reopen Fusion, then export again to carry on.'],
  invalid_job: ['The export settings are not valid.', 'Check the export settings, then try again.'],
  unsupported_protocol: ['This add-in cannot read the export settings.', 'Update the add-in, then export again.'],
  not_found: ['Fusion could not find the selected design.', 'Check the design selection, then export again.'],
  error: ['The export could not finish.', 'Check the export report in the output folder before trying again.'],
  canceled: ['The export stopped. Your saved files are still in the output folder.', 'Export again to carry on.'],
  cancelled: ['The export stopped. Your saved files are still in the output folder.', 'Export again to carry on.'],
  failed: ['The export failed. Your saved files are still in the output folder.', 'Check the export report in the output folder before trying again.'],
  done: ['The export finished.', 'Open the output folder to review the saved files.'],
};

const fusionRecord = value => value !== null && typeof value === 'object' && !Array.isArray(value);
const fusionNumber = value => typeof value === 'number' && Number.isFinite(value) && value >= 0;
const fusionKey = key => /^[a-z][a-z0-9_]{0,40}$/.test(key);
const fusionCount = value => Number.isSafeInteger(value) && value >= 0 ? value : '?';

// What a finished job's result says happened: [what, what to do next], or nothing.
function fusionOutcome(result) {
  const code = result.stopped_code || result.reason || result.state;
  if (code === 'done' && result.counts?.failed > 0) {
    return ['The export finished with failures.', 'Export again to retry them; the export report says why each failed.'];
  }
  if (code === 'done' && result.unread) {
    return ['The export finished, but Fusion could not read every folder or tool library, so designs may be missing.', 'Export again to retry; the export report says what is missing.'];
  }
  if (!code) return [];
  return typeof code === 'string' && Object.hasOwn(fusionGuidance, code) ? fusionGuidance[code] : fusionGuidance.error;
}

function renderFusionResult(result) {
  result = fusionRecord(result) && !(fusionAgent?.state === 'running' && fusionAgent.busy) ? result : null;
  // Polling the same completed export must not repeatedly take keyboard focus.
  const hadResult = !!fusionResult;
  fusionResult = result;
  renderFusionNext();
  $('f-open-report').hidden = !(result?.report_available === true);
  $('f-open-folder').hidden = !(result?.folder_available === true);
  const lines = [];
  if (result) {
    lines.push(...fusionOutcome(result));
    if (fusionRecord(result.counts)) {
      const counts = Object.entries(result.counts)
        .filter(([key, value]) => fusionKey(key) && fusionCount(value) !== '?');
      if (counts.length) lines.push(counts.map(([key, value]) => `${key.replaceAll('_', ' ')}: ${value}`).join('; '));
    }
    const rawSteps = result.seconds_per_step;
    const steps = fusionRecord(rawSteps) ? Object.fromEntries(
      Object.entries(rawSteps).filter(([, value]) => fusionNumber(value))) : null;
    const seconds = value => Number(value).toFixed(1);
    if (steps && Object.keys(steps).length) {
      const total = Object.values(steps).reduce((sum, value) => sum + value, 0);
      const other = Object.entries(steps).reduce((sum, [key, value]) =>
        sum + (['open', 'step', 'f3d', 'formats'].includes(key) ? 0 : value), 0);
      lines.push(`Time per design: ${seconds(total)} s (opening ${seconds(steps.open || 0)} s, STEP ${seconds(steps.step || 0)} s, .f3d ${seconds(steps.f3d || 0)} s, other ${seconds(other)} s)`);
    }
    if (fusionNumber(result.stall_max_seconds) && fusionCount(result.stalls_over_5s) !== '?') {
      lines.push(`Fusion paused at most ${seconds(result.stall_max_seconds)} s; ${result.stalls_over_5s} times over 5 s`);
    }
  }
  $('f-result').textContent = lines.filter(Boolean).join('\n');
  $('f-result').style.whiteSpace = 'pre-line';
  $('f-result').hidden = !lines.some(Boolean);
  $('f-result-title').hidden = $('f-result').hidden;
  fusionActions();
  if (!$('fusion').hidden) {
    if (!hadResult && !$('f-result-title').hidden) $('f-result-title').focus();
    else if ($('f-result-title').hidden && document.activeElement === $('f-result-title')) {
      $('fusion').querySelector('h1, h2').focus();
    }
  }
}

for (const [id, report] of [['f-open-report', true], ['f-open-folder', false]]) {
  $(id).addEventListener('click', async () => {
    try { await invoke('fusion_open_output', { report }); }
    catch (error) { $('f-result').textContent = String(error); $('f-result').hidden = false; }
  });
}

function fusionStopWatching() {
  if (fusionWatch) clearInterval(fusionWatch);
  fusionWatch = null;
}

// ---------------------------------------------------------------------------------------------
// Onshape

let onshapeRunning = false;
let onshapeSaved = 0;
let onshapeSummary = null;
let onshapeListed = null;
let hasSavedFiles = false;
let lastRequest = null;
let runFolder = null;
$('o-pace').value = 'normal';
$('o-drawing-formats').value = 'pdf';
$('o-shape-formats').value = 'step';
$('o-wait').checked = true;
try { $('o-wait').checked = localStorage.getItem('onshape-wait') !== 'false'; } catch (_) {}
$('o-wait').addEventListener('change', () => {
  try { localStorage.setItem('onshape-wait', String($('o-wait').checked)); } catch (_) {}
});
// Kept by the app and not by the page: a backup or an export that goes on by itself follows it too.
$('o-sign-in').checked = true;
invoke('onshape_sign_in_again', {}).then(on => { $('o-sign-in').checked = on !== false; updateOptions(); }).catch(() => {});
$('o-sign-in').addEventListener('change', async () => {
  const on = $('o-sign-in').checked;
  try {
    await invoke('onshape_sign_in_again', { on });
  } catch (e) {
    $('o-sign-in').checked = !on;
    message($('o-message'), String(e), true);
  }
  updateOptions();
});
let paceNoticeShown = false;
function paceNotice(text) {
  if (paceNoticeShown) return;
  paceNoticeShown = true;
  message($('o-message'), text);
}
try {
  const pace = localStorage.getItem('onshape-pace');
  if (pace === 'slow' || pace === 'normal') $('o-pace').value = pace;
  else if (pace != null) paceNotice('The saved Onshape pace was not recognized. Pace was reset to Normal.');
} catch (_) {
  paceNotice('The saved Onshape pace could not be read. Using Normal for this session.');
}
// During an export: from the next request on, and for the next export too.
$('o-run-pace').addEventListener('change', async () => {
  const slow = $('o-run-pace').value === 'slow';
  const request = lastRequest;
  const text = $('o-run-pace-message');
  try {
    // False: the export has just ended.
    if (!await invoke('onshape_pace', { slow })) return;
    if (request) request.slow = slow;
    message(text, 'Changed. It applies from the next request on.');
    $('o-pace').value = slow ? 'slow' : 'normal';
    refreshOptions();
    try { localStorage.setItem('onshape-pace', $('o-pace').value); } catch (_) {}
  } catch (e) {
    $('o-run-pace').value = slow ? 'normal' : 'slow';
    message(text, 'The export speed could not be changed. ' + (e?.message || String(e)), true);
  }
});
$('o-pace').addEventListener('change', () => {
  try { localStorage.setItem('onshape-pace', $('o-pace').value); } catch (_) {
    paceNotice('The Onshape pace could not be saved. Your choice applies to this session.');
  }
});

// The last export that did not finish, kept so that it can be resumed after a restart. Only the
// checked links are stored, never the pasted text, which could hold anything.
const UNFINISHED_KEY = 'onshape-unfinished';
const UNFINISHED_VERSION = 1;
let shownUnfinished = null;
let runPanelShown = false;

// Drawing formats beside PDF, as a request names them; nothing when it is PDF only.
function extraFormats(list) {
  return ['pdf,dwg', 'pdf,dxf', 'pdf,dwg,dxf'].includes(list) ? { drawingFormats: list } : {};
}

// Shape formats beside STEP, as a request names them; nothing when it is STEP only.
function extraShapes(list) {
  return list === 'step,parasolid' ? { shapeFormats: list } : {};
}

// The form shows what a resumed export was started with.
function showBasics(r) {
  $('o-step').checked = r.step !== false;
  $('o-drawings').checked = r.drawings !== false;
  $('o-wait').checked = r.waitForAllowance !== false;
  $('o-pace').value = r.slow ? 'slow' : 'normal';
}

// The known fields of a request, or null when one is missing or has the wrong type.
function checkedRequest(r) {
  if (!r || !Array.isArray(r.links) || !r.links.every(link => typeof link === 'string')) return null;
  if (typeof r.outputDir !== 'string' || !r.outputDir) return null;
  if (['step', 'drawings', 'slow', 'waitForAllowance'].some(name => typeof r[name] !== 'boolean')) return null;
  const all = r.allDocuments === true;
  if (!all && !r.links.length) return null;
  return {
    links: all ? [] : [...r.links], outputDir: r.outputDir, step: r.step, drawings: r.drawings,
    slow: r.slow, waitForAllowance: r.waitForAllowance,
    ...extraFormats(r.drawingFormats),
    ...(r.configurations === true ? { configurations: true } : {}),
    ...extraShapes(r.shapeFormats),
    ...(all ? { allDocuments: true } : r.wholeDocuments === true ? { wholeDocuments: true } : {}),
    ...(all && r.allWorkspaces === true ? { allWorkspaces: true } : {}),
    ...(all && Array.isArray(r.skipDocuments) && r.skipDocuments.length && r.skipDocuments.every(id => typeof id === 'string') ? { skipDocuments: [...r.skipDocuments] } : {}),
    ...(all && r.newestFirst === true ? { newestFirst: true } : {}),
    ...(typeof r.folders === 'boolean' ? { folders: r.folders } : {}),
    ...(all && r.companyDocuments === true ? { companyDocuments: true } : {}),
    ...(all && r.linkedDocuments === true ? { linkedDocuments: true } : {}),
    ...(all && typeof r.address === 'string' && r.address ? { address: r.address } : {}),
    ...(['3', 'all'].includes(r.versions) ? { versions: r.versions } : {}),
  };
}

// Damaged data and data of another version count as nothing stored.
function readUnfinished() {
  try {
    const stored = JSON.parse(localStorage.getItem(UNFINISHED_KEY));
    if (stored?.version !== UNFINISHED_VERSION) return null;
    if (typeof stored.lastRan !== 'number' || isNaN(new Date(stored.lastRan))) return null;
    const request = checkedRequest(stored.request);
    return request && { lastRan: stored.lastRan, request };
  } catch (_) {
    return null;
  }
}

function storeUnfinished(request) {
  const checked = checkedRequest(request);
  if (!checked) return;
  try {
    localStorage.setItem(UNFINISHED_KEY, JSON.stringify({ version: UNFINISHED_VERSION, lastRan: Date.now(), request: checked }));
  } catch (_) {}
}

// Another app window can have stored its own export since: change only the one of this run.
function ownUnfinished() {
  const saved = readUnfinished();
  return saved && lastRequest && saved.request.outputDir === lastRequest.outputDir ? saved : null;
}

function touchUnfinished(changes = {}) {
  const saved = ownUnfinished();
  if (saved) storeUnfinished({ ...saved.request, ...changes });
}
// A closed app or a power cut sends no last event, so the time is kept up to date during a run.
setInterval(() => { if (onshapeRunning) touchUnfinished(); }, 60000);

// The last request for each folder, for "Export again into this folder" after a check.
const REQUESTS_KEY = 'onshape-requests';
const REQUESTS_MAX = 20;
const folderKey = folder => plainFolder(folder).replace(/([^:\\/])[\\/]+$/, '$1');

function storedRequests() {
  try {
    const stored = JSON.parse(localStorage.getItem(REQUESTS_KEY));
    return Array.isArray(stored) ? stored.map(checkedRequest).filter(Boolean) : [];
  } catch (_) {
    return [];
  }
}

function rememberRequest(request) {
  const checked = checkedRequest(request);
  if (!checked) return;
  const others = storedRequests().filter(r => folderKey(r.outputDir) !== folderKey(checked.outputDir));
  try {
    localStorage.setItem(REQUESTS_KEY, JSON.stringify([...others, checked].slice(-REQUESTS_MAX)));
  } catch (_) {}
}

function knownRequest(folder) {
  return storedRequests().find(r => folderKey(r.outputDir) === folderKey(folder)) || null;
}

function forgetUnfinished() {
  try { localStorage.removeItem(UNFINISHED_KEY); return true; } catch (_) { return false; }
}

// Shown only while no export runs and no result, with its own Resume button, is on the screen.
function renderUnfinished() {
  const saved = onshapeRunning || runPanelShown ? null : readUnfinished();
  shownUnfinished = saved;
  $('unfinished').hidden = !saved;
  message($('unfinished-message'), '');
  $('unfinished-choose').hidden = true;
  if (!saved) return;
  const { links, outputDir, allDocuments, allWorkspaces, skipDocuments, companyDocuments, linkedDocuments, address } = saved.request;
  const whose = (skipDocuments ? 'the documents you chose' : 'all documents you own') + (companyDocuments ? ' and those of your company or school' : '') + (address ? ' at ' + address : '');
  const what = allDocuments ? whose + (allWorkspaces ? ', with their other workspaces' : '') + (linkedDocuments ? ', and documents your designs use' : '') : links.length + ' link' + (links.length === 1 ? '' : 's');
  $('unfinished-text').textContent = 'An Onshape export (' + what + ') into ' + outputDir + ' was not finished. It last ran on '
    + new Date(saved.lastRan).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' }) + '.';
}

function focusScreen() {
  for (const s of document.querySelectorAll('.screen')) if (!s.hidden) s.querySelector('h1, h2').focus();
}

// Another app window can have finished, dismissed, or replaced the export this line names.
function unfinishedAsShown() {
  const saved = readUnfinished();
  if (saved && shownUnfinished && JSON.stringify(saved.request) === JSON.stringify(shownUnfinished.request)) return saved;
  renderUnfinished();
  if ($('unfinished').hidden) focusScreen();
  return null;
}

$('unfinished-resume').addEventListener('click', () => {
  const saved = unfinishedAsShown();
  if (saved) return startOnshape(saved.request, true);
});
// The folder was moved or renamed, or its drive has another name now.
$('unfinished-choose').addEventListener('click', async () => {
  const saved = unfinishedAsShown();
  if (!saved) return;
  const outputDir = await invoke('choose_folder', { start: null, title: 'Choose the folder this export goes on in' });
  if (outputDir) return startOnshape({ ...saved.request, outputDir }, true);
});
$('unfinished-dismiss').addEventListener('click', async () => {
  if (!unfinishedAsShown()) return;
  // Also what would start it by itself at the next login.
  let forgotten = true;
  try { await invoke('onshape_forget_unfinished'); } catch (_) { forgotten = false; }
  if (!forgotten || !forgetUnfinished()) {
    message($('unfinished-message'), 'This could not be dismissed. Try again.', true);
    return;
  }
  renderUnfinished();
  focusScreen();
});

// The account's own documents need no links, so the link box makes room for the note.
// Only they can have their other workspaces saved: a link names its workspace.
$('o-all').checked = false;
$('o-workspaces').checked = false;
$('o-company').checked = false;
$('o-linked').checked = false;
$('o-address').value = '';
$('o-versions').value = '';
function updateScope() {
  $('o-company-field').hidden = !$('o-all').checked;
  $('o-links-field').hidden = $('o-all').checked;
  showOneTab();
  $('o-all-hint').hidden = !$('o-all').checked;
  $('o-workspaces-field').hidden = !$('o-all').checked;
  $('o-linked-field').hidden = !$('o-all').checked;
  refreshOptions();
}
// The address bar of Onshape always names the open tab, so such a link means the whole document
// unless the person asks for that tab alone.
$('o-one-tab').checked = false;
function showOneTab() {
  $('o-one-tab-field').hidden = $('o-all').checked || !/\/e\/[0-9a-f]/i.test($('o-links').value);
}
// options.js loads after this script.
function refreshOptions() {
  if (typeof updateOptions === 'function') updateOptions();
}
$('o-all').addEventListener('change', () => {
  message($('o-message'), '');
  updateScope();
});

// The checkbox shows what the output folder had last, and is sent only once the person changed it.
let foldersChosen = false;
let foldersShown = true;
$('o-folders').checked = true;
$('o-folders').addEventListener('change', () => { foldersChosen = true; });
async function showFolders() {
  if (foldersChosen) return;
  const outputDir = $('o-folder').value;
  try {
    const sorted = await invoke('onshape_folders', { outputDir });
    if (!foldersChosen && $('o-folder').value === outputDir) {
      $('o-folders').checked = foldersShown = sorted !== false;
      refreshOptions();
    }
  } catch (_) {
    // The export decides by the folder then, as long as nothing was chosen.
  }
}

async function onshapeOpen() {
  const available = await invoke('onshape_available');
  $('o-unavailable').hidden = available;
  $('o-start').disabled = !available || onshapeRunning;
  $('o-pick').disabled = !available || onshapeRunning;
  if (!$('o-folder').value) {
    suggestedFolder = await invoke('default_folder', { name: 'Onshape' });
    if (!$('o-folder').value) $('o-folder').value = rememberedFolder() || suggestedFolder;
    updateFolderText();
  }
  await showFolders();
}

// The folder this window suggested. The export makes it; any other folder must be there already.
let suggestedFolder = null;

// The folder chosen last, also after the app was closed. Version 0.2.0 kept only the folders it exported into.
const FOLDER_KEY = 'onshape-folder';
function rememberedFolder() {
  let folder = '';
  try { folder = localStorage.getItem(FOLDER_KEY) || ''; } catch (_) {}
  return folder || storedRequests().pop()?.outputDir || '';
}

// The folder's own name, or the whole path of a drive or a disk's top folder.
const folderName = path => path.split(/[\\/]/).filter(Boolean).pop()?.replace(/^([a-z]:)$/i, '$1\\') || path;

// Names the folder at "Save into" and beside Start, on the page of Onshape (o) or Fusion (f).
function showFolder(page) {
  const path = $(page + '-folder').value;
  $(page + '-folder-name').textContent = path ? folderName(path) : 'No folder chosen yet';
  $(page + '-folder-full').textContent = path;
  $(page + '-into').textContent = path ? 'Saves into ' + folderName(path) : '';
  $(page + '-into').title = path;
}
const updateFolderText = () => showFolder('o');

// Errors about the folder also stand at "Save into", beside the button that chooses another one.
const aboutFolder = text => /choose another folder|the folder does not answer/i.test(text);
function folderMessage(page, text) {
  const shown = aboutFolder(text);
  $(page + '-folder-message').textContent = shown ? text : '';
  $(page + '-folder-message').hidden = !shown;
  return shown;
}

// Why nothing can be saved into this folder, or ''. The start of an export asks again.
async function saveFolderProblem(folder) {
  try {
    const problem = await invoke('save_folder_problem', { path: folder });
    return typeof problem === 'string' ? problem : '';
  } catch (_) {
    return '';
  }
}

async function chooseFolder() {
  const folder = await invoke('choose_folder', { start: $('o-folder').value });
  if (!folder) return;
  $('o-folder').value = folder;
  updateFolderText();
  startMessage('');
  const problem = await saveFolderProblem(folder);
  if ($('o-folder').value !== folder) return;
  // A refused folder stays on the page, because the message is about it, and is not remembered.
  if (problem) startMessage(problem);
  else try { localStorage.setItem(FOLDER_KEY, folder); } catch (_) {}
  foldersChosen = false;
  await showFolders();
}
$('o-choose').addEventListener('click', chooseFolder);

function startMessage(text) {
  message($('o-message'), text, !!text);
  return folderMessage('o', text);
}

// An error about the links goes away as soon as they are edited.
$('o-links').addEventListener('input', () => { message($('o-message'), ''); showOneTab(); refreshOptions(); });

$('o-form').addEventListener('submit', (e) => {
  e.preventDefault();
  startOnshape(formRequest($('o-all').checked));
});

// What the form asks for. "all": every document of the account instead of the links.
function formRequest(all) {
  return {
    links: all ? [] : $('o-links').value.split(/\r?\n/),
    ...(all || $('o-one-tab').checked ? {} : { wholeDocuments: true }),
    outputDir: $('o-folder').value,
    ...(suggestedFolder && $('o-folder').value === suggestedFolder ? { createFolder: true } : {}),
    step: $('o-step').checked,
    drawings: $('o-drawings').checked,
    ...($('o-drawings').checked ? extraFormats($('o-drawing-formats').value) : {}),
    ...($('o-step').checked && $('o-configurations').checked ? { configurations: true } : {}),
    ...($('o-step').checked ? extraShapes($('o-shape-formats').value) : {}),
    slow: $('o-pace').value === 'slow',
    waitForAllowance: $('o-wait').checked,
    ...(all ? { allDocuments: true } : {}),
    ...(all && $('o-workspaces').checked ? { allWorkspaces: true } : {}),
    ...(all && $('o-company').checked ? { companyDocuments: true } : {}),
    ...(all && $('o-linked').checked ? { linkedDocuments: true } : {}),
    ...(all && $('o-address').value.trim() ? { address: $('o-address').value.trim() } : {}),
    ...($('o-versions').value ? { versions: $('o-versions').value } : {}),
    ...(foldersChosen ? { folders: $('o-folders').checked } : {}),
  };
}

// fromLine: resumed from the line about an unfinished export, which then also shows a refusal.
let pendingStart = null;

// A click before the start command is sent must not turn into an export afterward.
async function stopOnshape() {
  resumeGeneration++;
  const pending = pendingStart;
  if (pending) pending.stopped = true;
  if (pending && !pending.sent) return;
  const stopped = await invoke('onshape_stop');
  if (pending && stopped !== false) pending.accepted = true;
}

async function startOnshape(request, fromLine = false, automatic = false) {
  if (onshapeRunning) return;
  if (!automatic) resumeGeneration++;
  const pending = { stopped: false, sent: false, accepted: false };
  pendingStart = pending;
  // Going on later needs the folder with what was saved in it, so it is not made again then.
  // A link to one tab stands for its whole document then too.
  const { createFolder, ...kept } = request;
  lastRequest = kept;
  runFolder = request.outputDir;
  beginRun(null);
  startMessage('');
  try {
    await eventsReady;
    if (pending.stopped) {
      handleEvent({ type: 'ended', state: 'canceled' });
      return;
    }
    pending.sent = true;
    await invoke('onshape_start', request);
    if (pending.stopped && !pending.accepted && onshapeRunning) await invoke('onshape_stop');
    rememberRequest(request);
    if (fromLine && $('onshape').hidden) show('onshape');
  } catch (e) {
    onshapeRunning = false;
    runPanelShown = false;
    $('o-run').hidden = true;
    showStart(true);
    renderUnfinished();
    if (fromLine && shownUnfinished) {
      const text = e?.message || String(e);
      message($('unfinished-message'), text, true);
      $('unfinished-choose').hidden = !aboutFolder(text);
      $('unfinished-resume').focus();
      return;
    }
    const folder = startMessage(e?.message || String(e));
    if (!$('onshape').hidden) $(folder ? 'o-choose' : request.allDocuments ? 'o-all' : 'o-links').focus();
  } finally {
    if (pendingStart === pending) pendingStart = null;
  }
}

// Every item that was not saved stays listed: the status line shows only the newest error.
function clearFailedItems() {
  $('o-failed').hidden = true;
  $('o-failed-list').textContent = '';
  $('o-marks').hidden = true;
  $('o-marks-list').textContent = '';
  marked = new Set();
}
// Designs whose end mark stands before the last step: Onshape's STEP file holds only the steps before it.
let marked = new Set();
function showEndMark(ev) {
  const name = [ev.document, ev.tab].filter(Boolean).join(', ');
  if (marked.has(ev.link || name)) return;
  marked.add(ev.link || name);
  // A version or a revision, such as one that another design uses.
  const fixed = /\/[vm]\//.test(ev.link || '');
  $('o-marks-list').appendChild(resultRow(name + ': A STEP file from Onshape goes only as far as step ' + ev.step + ' of ' + ev.steps + ', because the end mark in Onshape '
    + (fixed ? 'stood there in this version of the design. The saved history has the finished shape. A version never changes, so another export gives the same STEP file.'
      : 'stands there. The saved history has the finished shape. For a STEP file of the whole part, drag the end mark to the end and export again.'), ev.link || name));
  $('o-marks').hidden = false;
}
function showFailedItem(ev) {
  const name = [ev.document, ev.tab].filter(Boolean).join(', ');
  $('o-failed-list').appendChild(resultRow(name + ': ' + ev.reason, ev.link || name));
  $('o-failed').hidden = false;
}

let countedProgress = false;
function beginRun(job) {
  clearFailedItems();
  onshapeRunning = true;
  runView = null;
  runNow = null;
  runPaused = false;
  runPausedAt = 0;
  $('o-view').hidden = true;
  layoutPage();
  listFilter = null;
  listFollows = true;
  resetStop();
  runPanelShown = true;
  renderUnfinished();
  countedProgress = false;
  onshapeSaved = 0;
  onshapeSummary = null;
  onshapeListed = null;
  hasSavedFiles = false;
  $('o-run').querySelector('.progress').hidden = false;
  showStart(false);
  $('o-docs').hidden = true;
  $('o-run').hidden = false;
  $('o-result-title').hidden = true;
  $('o-paused').hidden = true;
  $('o-saved').textContent = '';
  // A "Forget my sign-in" result belongs to the form, not to the run that replaces it.
  $('o-forget-msg').textContent = '';
  message($('o-step-text'), 'Opening Onshape in the browser…');
  setProgress($('o-run'), 0, 0, '');
  $('o-stop').hidden = false;
  $('o-stop').disabled = false;
  $('o-live').hidden = false;
  // A job from another program brings its own pace.
  $('o-run-speed').hidden = !!job;
  $('o-run-pace').value = lastRequest?.slow ? 'slow' : 'normal';
  message($('o-run-pace-message'), '');
  for (const id of ['o-resume', 'o-open', 'o-again']) $(id).hidden = true;
  if (!$('onshape').hidden) $('o-stop').focus();
  const banner = $('o-job');
  if (job) {
    banner.textContent = 'Exporting for ' + (job.requester || 'another program on this computer') + '.';
    banner.hidden = false;
  } else {
    banner.hidden = true;
  }
}

// One plain sentence per fixed halt code the CLI and window report with `finished`.
const ONSHAPE_HALT = {
  limit: "Onshape's request allowance is used up; continue later.",
  disk_full: 'The output disk is full. Free some space or choose another folder, then run it again.',
  browser_closed: 'The browser window was closed. Run it again to carry on.',
  network: 'Onshape could not be reached. Check the internet connection, then run it again.',
  list_incomplete: 'The list of your documents could not be read to the end, so nothing was exported. Check that Onshape opens in your browser, then run it again.',
  other: 'The export stopped early. Check lifeboat-onshape.log in the output folder, then run it again.',
};

// Counts only; what was left out is said, so a short list never passes for the whole account.
function listedText(ev) {
  const parts = [[ev.not_owned, 'owned by another account'], [ev.trashed, 'in the trash']]
    .filter(([count]) => count > 0).map(([count, what]) => count + ' ' + what);
  const host = ev.host || 'cad.onshape.com';
  const company = ev.company ?? null;
  const own = ev.documents - (company || 0);
  return (ev.documents ? 'You own ' + own + ' document' + (own === 1 ? '' : 's') + ' on ' + host + '.'
      + (company === null ? '' : ' Your company or school owns ' + company + ' more that you can open.')
    : ev.folders_not_opened || company !== null ? 'No documents were found on ' + host + '.' : 'This account owns no documents on ' + host + '.')
    + (parts.length ? ' Left out: ' + parts.join('; ') + '.' : '') + notOpenedText(ev);
}

// Said with the count and again at the end: documents in these folders may be missing.
function notOpenedText(ev) {
  const n = ev?.folders_not_opened;
  return n > 0 ? ' ' + n + (n === 1 ? ' folder could not be opened, so documents in it' : ' folders could not be opened, so documents in them')
    + ' may be missing. Export those documents with their links.' : '';
}

// "2 drawing tabs and 1 feature studio tab" from the counts per type in `finished`.
function notSavedText(counts) {
  const parts = Object.entries(counts || {}).map(([kind, n]) => n + ' ' + kind.replace(/_/g, ' ') + ' tab' + (n === 1 ? '' : 's'));
  if (parts.length < 3) return parts.join(' and ');
  return parts.slice(0, -1).join(', ') + ', and ' + parts[parts.length - 1];
}

// Tabs with nothing in them are not failures, and no file is missing for them.
function emptyText(n) {
  return n ? n + ' empty tab' + (n === 1 ? '' : 's') + ', nothing to save' : '';
}

function sameShapeText(n) {
  return n ? 'Configurations of ' + n + ' tab' + (n === 1 ? '' : 's') + ' were not saved, because Onshape gave the same shape for all of them' : '';
}

// A note and never a failure: the overview page names these documents.
function linkedText(linked) {
  const { designs, documents, other_revision: older } = linked || {};
  if (!designs) return '';
  const start = designs + (designs === 1 ? ' design uses' : ' designs use') + ' parts from ';
  const missing = documents === 1 ? '1 document that isn’t in this backup' : documents + ' documents that aren’t in this backup';
  if (!older) return start + missing;
  if (!documents) return start + older + (older === 1 ? ' document' : ' documents') + ' that this backup has only in part or at another revision';
  return start + missing + ', and from ' + older + ' that it has only in part or at another revision';
}

// The same sentence as on the overview page: `more_configurations_text` in the exporter.
function configurationsText(more) {
  if (!more) return '';
  const { tabs = 0, in_all = 0, saved = 0, not_known = 0 } = more;
  const count = n => n >= 1000000 ? 'more than 1,000,000' : n.toLocaleString('en-US');
  let text = '';
  if (tabs) {
    const each = tabs === 1 ? '' : ' of each';
    text = count(tabs) + (tabs === 1 ? ' tab has' : ' tabs have') + ' more configurations in Onshape';
    if (!in_all) text += ' than are saved.';
    else if (!saved) text += ' (' + count(in_all) + ' in all), and only the default one' + each + ' is saved.';
    else text += ' than are saved (' + count(in_all) + ' in all, ' + count(saved) + ' saved beside the default one' + each + ').';
    if (not_known) text += not_known === 1 ? ' For 1 other tab, this is not known.' : ' For ' + count(not_known) + ' others, such as assemblies, this is not known.';
  } else if (not_known) {
    text = not_known === 1 ? 'Whether 1 tab has more configurations than the saved one is not known.'
      : 'Whether ' + count(not_known) + ' tabs, such as assemblies, have more configurations than the saved one is not known.';
  }
  return text;
}

function endRun(state, text) {
  if (state === 'canceled') text = hasSavedFiles ? 'Cancelled. Your saved documents are still in the folder. Choose Resume to carry on.' : 'Cancelled. Choose Resume to carry on.';
  if (onshapeSummary) {
    const { saved, failed, skipped, renamed, notSaved, empty, sameShape, linked, configurations } = onshapeSummary;
    const counts = saved + ' saved, ' + failed + ' failed, ' + skipped + ' already saved' + (renamed ? ', ' + renamed + ' renamed' : '') + '.' + (notSaved ? ' Not saved: ' + notSaved + '.' : '') + (empty ? ' ' + empty + '.' : '') + (sameShape ? ' ' + sameShape + '.' : '') + (linked ? ' ' + linked + '.' : '') + (configurations ? ' ' + configurations : '');
    // Finished supplies counts; ended supplies the outcome and guidance. Render once.
    // Remove only counted prefixes: the next sentence or clause can explain a halt.
    let guidance = (text || '').replace(/Saved \d+ (?:tabs?|Part Studios?)(?:\. |; )/g, '');
    // `other` has no fixed cause, so the message that came with it says more.
    if (state === 'failed' && onshapeSummary.halted && !(onshapeSummary.halted === 'other' && guidance)) guidance = ONSHAPE_HALT[onshapeSummary.halted] || ONSHAPE_HALT.other;
    if (state === 'done') guidance = onshapeListed && !onshapeListed.documents ? listedText(onshapeListed) : 'Open the folder to see your files or choose Export more.';
    if (state === 'failed' && !guidance) guidance = 'Check lifeboat-onshape.log in the output folder before trying again.';
    if (state === 'failed' && !/run (?:it|the export) again|retry|trying again|continue|free|space/i.test(guidance)) guidance += ' Run it again to retry the remaining items.';
    text = counts + ' ' + guidance;
    if (!text.includes(notOpenedText(onshapeListed))) text += notOpenedText(onshapeListed);
    message($('o-step-text'), '');
  }
  // Never pull focus out of a field the person may be typing in.
  const typing = ['INPUT', 'TEXTAREA', 'SELECT'].includes(document.activeElement?.tagName);
  const moveFocus = !$('onshape').hidden && !typing;
  onshapeRunning = false;
  $('o-stop').hidden = true;
  $('o-live').hidden = true;
  $('o-paused').hidden = true;
  $('o-run').querySelector('.progress').hidden = state !== 'done' && !hasSavedFiles && !countedProgress;
  const bar = $('o-run').querySelector('.bar');
  if (state === 'done') {
    $('o-step-text').textContent = text || ('Saved ' + onshapeSaved + ' Part Studio' + (onshapeSaved === 1 ? '' : 's') + '. Open the folder to see your files or choose Export more.');
    setProgress($('o-run'), 1, 1, 'Complete');
  } else if (state !== 'failed') {
    $('o-step-text').textContent = text || 'Stopped. Choose Export more to start again.';
  }
  $('o-resume').hidden = !(lastRequest && state !== 'done');
  $('o-open').hidden = false;
  $('o-again').hidden = false;
  $('o-job').hidden = true;
  if (state !== 'done') {
    bar.removeAttribute('aria-valuenow');
    bar.setAttribute('aria-valuetext', state === 'failed' ? 'Failed' : 'Cancelled');
  }
  if (state === 'failed') message($('o-step-text'), text || 'The export failed. Check lifeboat-onshape.log in the output folder before trying again.', true);
  $('o-result-title').hidden = false;
  if (moveFocus) $('o-result-title').focus();
}

// The row wraps to show its whole text; the tooltip adds the folder.
function resultRow(text, fullText = text) {
  const li = document.createElement('li');
  li.textContent = text;
  li.title = fullText;
  return li;
}

let allowanceDay = '';
let allowanceWarned = false;
function clearOldAllowance(day = new Date().toISOString().slice(0, 10)) {
  if (allowanceDay !== day) {
    allowanceDay = day;
    allowanceWarned = false;
    $('o-allowance').hidden = true;
    $('o-allowance').textContent = '';
  }
}
setInterval(clearOldAllowance, 60000);

function handleEvent(ev) {
  switch (ev.type) {
    case 'started':
      // A replayed start is already stored, or was finished or dismissed since.
      if (!restoring && lastRequest && ev.documents) storeUnfinished({ ...lastRequest, links: ev.documents });
      if (typeof backupEvent === 'function') backupEvent(ev);
      break;
    case 'allowance': {
      clearOldAllowance();
      if (ev.day !== allowanceDay) break;
      const warning = $('o-allowance');
      // Some of Onshape's numbers are full again within a minute; low means that this one was not.
      if (!ev.low) {
        warning.hidden = true;
        warning.textContent = '';
        allowanceWarned = false;
      } else if (ev.remaining === 0) {
        warning.textContent = "Onshape's request allowance is used up." + (lastRequest?.waitForAllowance ? ' CAD Lifeboat waits and carries on by itself.' : ' Try tomorrow.');
        warning.hidden = false;
      } else if (!allowanceWarned) {
        warning.textContent = 'Onshape’s request allowance is running low.';
        warning.hidden = false;
        allowanceWarned = true;
      }
      break;
    }
    case 'request':
      // Request counts remain in the export log.
      break;
    case 'step':
      message($('o-step-text'), ev.text);
      break;
    case 'listed':
      onshapeListed = ev;
      if (lastRequest?.allDocuments && !lastRequest.skipDocuments) rememberOwned(lastRequest, ev.documents);
      message($('o-step-text'), listedText(ev));
      break;
    case 'progress':
      countedProgress = ev.n > 0 || ev.total > 0;
      $('o-run').querySelector('.progress').hidden = false;
      $('o-paused').hidden = true;
      setProgress($('o-run'), ev.n, ev.total, ev.total ? ev.n + ' of ' + ev.total + ' items' : ev.n + ' items so far');
      break;
    case 'failed_item':
      showFailedItem(ev);
      break;
    case 'paused':
      $('o-paused').textContent = 'Onshape asked CAD Lifeboat to slow down. Paused until ' + clock(ev.until) + '; CAD Lifeboat carries on by itself.';
      $('o-paused').hidden = false;
      break;
    case 'resumed':
      $('o-paused').hidden = true;
      break;
    case 'saved': {
      hasSavedFiles = true;
      const name = String(ev.path).split(/[\\/]/).pop();
      const li = resultRow(name, String(ev.path));
      $('o-saved').prepend(li);
      if (isBundle(name)) onshapeSaved += 1;
      break;
    }
    case 'end_mark':
      showEndMark(ev);
      break;
    case 'no_step': {
      const li = resultRow(ev.part_studio + ': only sketches, so no STEP file');
      li.className = 'skip';
      $('o-saved').prepend(li);
      break;
    }
    case 'sign_in_needed':
      $('o-run').querySelector('.progress').hidden = true;
      $('o-step-text').textContent = 'Sign in to Onshape in the browser window CAD Lifeboat opened. CAD Lifeboat carries on when you have.';
      break;
    case 'error':
      message($('o-step-text'), ev.plain, true);
      break;
    case 'finished':
      onshapeSummary = { saved: ev.saved, failed: ev.failed, skipped: ev.skipped || 0, renamed: ev.renamed || 0, halted: typeof ev.halted === 'string' ? ev.halted : '', notSaved: notSavedText(ev.not_saved), notSavedTabs: Object.values(ev.not_saved || {}).reduce((sum, n) => sum + n, 0), empty: emptyText(ev.empty_tabs), sameShape: sameShapeText(ev.same_shape_tabs), linked: linkedText(ev.linked_documents), configurations: configurationsText(ev.configurations) };
      break;
    case 'overview':
      takeView(ev);
      break;
    case 'now':
      runNow = ev;
      renderSeconds();
      break;
    case 'pause':
      setPaused(ev.paused);
      showRun();
      break;
    case 'ended':
      if (ev.state === 'done') {
        if (ownUnfinished()) forgetUnfinished();
      } else if (!restoring) {
        touchUnfinished();
      }
      endRun(ev.state, ev.message);
      endOfRun(ev.state, ev.message);
      // Resume after this is a click, so the browser window may show.
      if (lastRequest) delete lastRequest.quiet;
      if (typeof backupEvent === 'function') backupEvent(ev);
      break;
  }
}

function receiveEvent(payload) {
  const ev = payload.event;
  if (payload.job) {
    // A job from another program: show it like the window's own export.
    if (ev.type === 'job_status') {
      const s = ev.status;
      if (!onshapeRunning) {
        show('onshape');
        lastRequest = null;
        runFolder = payload.output_dir;
        beginRun({ requester: payload.requester });
      }
      if (s.progress && s.progress.total) countedProgress = true;
      if (s.progress && s.progress.total) setProgress($('o-run'), s.progress.done, s.progress.total, s.progress.done + ' of ' + s.progress.total + ' items');
      if (s.message) message($('o-step-text'), s.message);
      $('o-paused').hidden = !s.paused_until;
      if (s.paused_until) $('o-paused').textContent = 'Onshape asked CAD Lifeboat to slow down. Paused until ' + clock(s.paused_until) + '; CAD Lifeboat carries on by itself.';
      $('o-saved').textContent = '';
      for (const path of (s.saved || []).slice().reverse()) {
        const li = resultRow(String(path).split(/[\\/]/).pop(), String(path));
        $('o-saved').appendChild(li);
      }
      hasSavedFiles = (s.saved || []).length > 0;
      onshapeSaved = (s.saved || []).filter(isBundle).length;
      if (['done', 'failed', 'canceled'].includes(s.state)) endRun(s.state, s.message);
    }
    return;
  }
  handleEvent(ev);
}

// Windows folders come back in their long form (\\?\D:\Exports); use the form the person chose.
function plainFolder(path) {
  return String(path).replace(/^\\\\\?\\UNC\\/, '\\\\').replace(/^\\\\\?\\/, '');
}

let lastSequence = 0;
function receiveOrdered(payload) {
  if (payload.sequence <= lastSequence) return;
  lastSequence = payload.sequence;
  if (!payload.job && (payload.event.type === 'started' || (!onshapeRunning && payload.event.type !== 'ended'))) {
    runFolder = payload.output_dir;
    // A backup was started by the app, not by this window: it says what it asked for.
    const request = payload.event.request;
    if (request) lastRequest = { ...request, outputDir: plainFolder(request.outputDir) };
    beginRun(null);
  }
  receiveEvent(payload);
}
// Subscribe first; buffer live events while the retained state is read.
const pendingEvents = [];
let restoring = true;
const eventsReady = listen('onshape-event', payload => {
  if (restoring) pendingEvents.push(payload);
  else receiveOrdered(payload);
}).then(async () => {
  try {
    const history = await invoke('onshape_history');
    if (history.request) lastRequest = {
      links: history.request.documents, outputDir: plainFolder(history.request.output_dir), step: history.request.step,
      drawings: history.request.drawings,
      slow: history.request.slow, waitForAllowance: history.request.wait_for_allowance,
      ...extraFormats(['pdf', history.request.drawing_dwg && 'dwg', history.request.drawing_dxf && 'dxf'].filter(Boolean).join(',')),
      ...(history.request.configurations ? { configurations: true } : {}),
      ...extraShapes(history.request.shape_parasolid ? 'step,parasolid' : ''),
      ...(history.request.all_documents ? { allDocuments: true } : {}),
      ...(history.request.all_documents && history.request.all_workspaces ? { allWorkspaces: true } : {}),
      ...(history.request.all_documents && history.request.skip_documents?.length ? { skipDocuments: history.request.skip_documents } : {}),
      ...(history.request.all_documents && history.request.newest_first ? { newestFirst: true } : {}),
      ...(typeof history.request.folders === 'boolean' ? { folders: history.request.folders } : {}),
      ...(history.request.all_documents && history.request.company_documents ? { companyDocuments: true } : {}),
      ...(history.request.all_documents && history.request.linked_documents ? { linkedDocuments: true } : {}),
      ...(history.request.all_documents && history.request.address ? { address: history.request.address } : {}),
      ...(history.request.versions ? { versions: history.request.versions } : {}),
    };
    if (history.events.length) show('onshape');
    for (const payload of history.events) receiveOrdered(payload);
  } finally {
    restoring = false;
    for (const payload of pendingEvents) receiveOrdered(payload);
  }
}).catch(e => message($('o-message'), String(e), true)).then(renderUnfinished);

$('o-stop').addEventListener('click', async () => {
  $('o-stop').disabled = true;
  message($('o-step-text'), 'Stopping…');
  try {
    // The ordered ended event owns the outcome, including a run that just finished.
    await stopOnshape();
  } catch (e) {
    $('o-stop').disabled = false;
    message($('o-step-text'), e.message || String(e), true);
  }
});

$('o-resume').addEventListener('click', () => { if (lastRequest) startOnshape(lastRequest); });
$('o-open').addEventListener('click', () => invoke('open_folder', { path: runFolder || $('o-folder').value }));
$('o-again').addEventListener('click', () => {
  $('o-run').hidden = true;
  showStart(true);
  $('o-links').value = '';
  $('o-all').checked = false;
  $('o-workspaces').checked = false;
  foldersChosen = false;
  $('o-company').checked = false;
  $('o-linked').checked = false;
  $('o-address').value = '';
  $('o-versions').value = '';
  updateScope();
  runPanelShown = false;
  renderUnfinished();
  $('o-links').focus();
  onshapeOpen();
});

$('o-forget').addEventListener('click', async () => {
  try {
    const removed = await invoke('onshape_forget_sign_in');
    $('o-forget-msg').textContent = removed ? 'Done. Onshape will ask you to sign in next time.' : 'No saved sign-in to forget. Start an export to sign in to Onshape.';
  } catch (e) {
    message($('o-forget-msg'), String(e), true);
  }
});
