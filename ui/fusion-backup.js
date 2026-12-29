// "Keep this backup up to date" for Fusion: the offer on the Fusion page, the message before a
// backup starts, and the lines about its dates. The app keeps the dates and starts the backup;
// this only shows them and passes the answers on.
const FUSION_DECLINED_KEY = 'fusion-backup-declined';
let fusionBackupView = null;
// The export the person did not want to keep up to date.
let fusionDeclined = null;
try { fusionDeclined = localStorage.getItem(FUSION_DECLINED_KEY) || null; } catch (_) {}
// The message that a screen reader has been told.
let fusionAskSaid = null;

function fusionBackupRunning() { return fusionBackupView?.phase === 'running'; }

// How the last backup ended, in the words of the page of a running export.
function fusionBackupEnded(last) {
  if (last.outcome === 'done') return 'It finished.';
  if (last.outcome === 'stopped') return 'It was stopped.';
  if (last.reason === 'lost') return FUSION_LOST.join('. ');
  // These two ran to their end, so their words are those of a finished export.
  const result = { failures: { state: 'done', counts: { failed: 1 } }, unread: { state: 'done', unread: true } }[last.reason];
  return fusionOutcome(result || { state: 'failed', reason: last.reason }).join(' ');
}

function fusionBackupNext(view, now) {
  switch (view.phase) {
    case 'running': return 'It is running now. You cannot use Fusion until it ends.';
    case 'later': return 'Next backup: CAD Lifeboat asks again at ' + waitUntil(view.later * 1000) + '.';
    case 'no_folder': return 'That folder is empty, is not there, or does not answer. The backup goes on when it is back.';
    case 'closed': return 'The backup is due. Open Fusion with the FusionBulkExport add-in on. CAD Lifeboat tells you before the backup starts.';
    case 'too_old': return 'The backup is due. Update the add-in on the Fusion page first.';
    case 'busy': return 'The backup is due. It waits until Fusion has finished its export.';
    case 'not_due': return view.next * 1000 > now ? 'Next backup: ' + backupDate(view.next) + '.' : 'Next backup: within an hour.';
    default: return 'The backup is due.';
  }
}

function fusionBackupText(view, now = Date.now()) {
  const lines = ['Your Fusion designs are backed up ' + BACKUP_EVERY[view.every] + ' into ' + plainFolder(view.output_dir) + '.', fusionBackupNext(view, now)];
  if (view.last) lines.push('Last backup: ' + backupDate(view.last.at) + '. ' + fusionBackupEnded(view.last));
  return lines.join('\n');
}

// The minutes count down on the page. A screen reader is told once for each message, with the time.
function renderFusionAsk(now = Date.now()) {
  const view = fusionBackupView;
  const asking = view?.state === 'on' && view.phase === 'asking';
  $('fb-ask').hidden = !asking;
  if (!asking) {
    fusionAskSaid = null;
    setText('fb-ask-said', '');
    return;
  }
  const unusable = ' Fusion can’t be used while it runs.';
  const ready = 'The Fusion backup is ready to start.' + unusable;
  const minutes = view.starts && Math.max(1, Math.ceil((view.starts * 1000 - now) / 60000));
  setText('fb-ask-text', minutes ? 'The Fusion backup starts in ' + plural(minutes, 'minute') + '.' + unusable : ready);
  const key = view.starts || 'waits';
  if (fusionAskSaid === key) return;
  fusionAskSaid = key;
  setText('fb-ask-said', minutes ? 'The Fusion backup starts at ' + waitUntil(view.starts * 1000) + '.' + unusable : ready);
}

function renderFusionBackup() {
  const view = fusionBackupView;
  const on = view?.state === 'on';
  const damaged = view?.state === 'damaged';
  // Offered where the export was started, and not on every page.
  const offer = !!view?.offer && view.offer !== fusionDeclined && !$('fusion').hidden && !fusionMine;
  $('fusion-backup').hidden = !on && !damaged && !offer;
  $('fb-offer').hidden = !offer;
  $('fb-on-state').hidden = !on;
  $('fb-damaged').hidden = !damaged;
  // There is one Fusion backup, so another folder takes the place of the one that is on.
  $('fb-replaces').hidden = !offer || !on;
  setText('fb-replaces', on ? 'This replaces your backup into ' + plainFolder(view.output_dir) + '. Its saved files stay, but they are no longer kept up to date.' : '');
  renderFusionAsk();
  if (!on) return;
  setText('fb-text', fusionBackupText(view));
  // "Start now" does the same.
  $('fb-now').hidden = view.phase === 'asking';
  $('fb-now').disabled = view.phase === 'running';
  $('fb-by-itself-on').checked = view.start_by_itself;
}

async function fusionBackupRefresh() {
  renderFusionBackup();
  try { fusionBackupView = await tauri.core.invoke('fusion_backup_status'); } catch (_) { return; }
  renderFusionBackup();
}

async function fusionBackupCommand(command, args) {
  message($('fb-message'), '');
  try {
    await invoke(command, args);
    return true;
  } catch (e) {
    message($('fb-message'), e?.message || String(e), true);
    return false;
  } finally {
    await fusionBackupRefresh();
  }
}

function fusionDecline(id) {
  fusionDeclined = id;
  try { localStorage.setItem(FUSION_DECLINED_KEY, id); } catch (_) {}
}

// The clicked button is gone: the focus goes to one that is there, or to the heading of the page.
function fusionBackupFocus() {
  const next = ['fb-now', 'fb-off'].map($).find(button => !$('fb-on-state').hidden && !button.hidden && !button.disabled);
  if (next) next.focus();
  else focusScreen();
}

async function fusionBackupStart() {
  if (!await fusionBackupCommand('fusion_backup_answer', { answer: 'start' })) return;
  if ($('fusion').hidden) show('fusion');
  else {
    await pollFusion();
    if (!fusionViewShown()) fusionBackupFocus();
  }
}

$('fb-every').value = 'week';
$('fb-by-itself').checked = false;
$('fb-on').addEventListener('click', async () => {
  if (await fusionBackupCommand('fusion_backup_on', { every: $('fb-every').value, startByItself: $('fb-by-itself').checked })) fusionBackupFocus();
});
$('fb-not-now').addEventListener('click', () => {
  if (fusionBackupView?.offer) fusionDecline(fusionBackupView.offer);
  renderFusionBackup();
  fusionBackupFocus();
});
$('fb-off').addEventListener('click', async () => {
  if (!await fusionBackupCommand('fusion_backup_off')) return;
  // Who just switched it off is not asked again before the next export.
  if (fusionBackupView?.offer) fusionDecline(fusionBackupView.offer);
  renderFusionBackup();
  fusionBackupFocus();
});
// After an error, the refresh shows what is still set.
$('fb-by-itself-on').addEventListener('change', () => fusionBackupCommand('fusion_backup_by_itself', { startByItself: $('fb-by-itself-on').checked }));
$('fb-now').addEventListener('click', fusionBackupStart);
$('fb-start').addEventListener('click', fusionBackupStart);
for (const [id, answer] of [['fb-later', 'hour'], ['fb-skip', 'skip']]) {
  $(id).addEventListener('click', async () => {
    if (await fusionBackupCommand('fusion_backup_answer', { answer })) fusionBackupFocus();
  });
}

// The app says when there is something new to show.
listen('fusion-backup', fusionBackupRefresh).catch(() => {});
setInterval(fusionBackupRefresh, 30000);
setInterval(() => renderFusionAsk(), 5000);
fusionBackupRefresh();
