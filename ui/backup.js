// "Keep this backup up to date": the offer after an export of all documents, and the line that says
// when the next backup is due. The app keeps the dates and starts the backup; this only shows them.
const BACKUP_EVERY = { day: 'every day', week: 'every week', month: 'every month' };
const BACKUP_ENDED = {
  done: 'It finished.',
  failed: 'It could not save everything.',
  stopped: 'It was stopped.',
  sign_in: 'It is waiting for you to sign in to Onshape. Click Back up now.',
};
let backupView = null;
// An export of all documents just finished, and the person has not answered yet.
let backupOffered = false;

// "Monday, December 28", in the person's time zone.
function backupDate(seconds) {
  return new Date(seconds * 1000).toLocaleDateString('en-US', { weekday: 'long', month: 'long', day: 'numeric' });
}

function backupText(view) {
  const which = view.some_left_out ? 'The documents you chose' : 'All documents you own';
  const lines = [which + ' are backed up ' + BACKUP_EVERY[view.every] + ' into ' + plainFolder(view.output_dir) + '.'];
  // Switched on in an earlier version. Nothing starts there, so no next date is named.
  if (view.folder_refused) {
    lines.push('No new backup starts there, because uninstalling CAD Lifeboat can delete that folder. Export all your documents into another folder, then switch the backup on there.');
    return lines.join('\n');
  }
  if (view.folder_missing) lines.push('That folder is not there now, or it is empty. The backup runs when your disk is back.');
  else if (view.next * 1000 <= Date.now()) lines.push('Next backup: as soon as nothing else is running.');
  else lines.push('Next backup: ' + backupDate(view.next) + '. CAD Lifeboat must be open then. It opens by itself when you log in.');
  if (view.last) {
    const how = view.last.outcome !== 'running' ? BACKUP_ENDED[view.last.outcome] : onshapeRunning ? 'It is running now.' : 'It did not finish.';
    lines.push('Last backup: ' + backupDate(view.last.at) + '. ' + how);
  }
  return lines.join('\n');
}

function renderBackup() {
  const view = backupView;
  // On the start page, and where the next export begins. Elsewhere it would look like part of that page.
  const here = !$('home').hidden || (!$('onshape').hidden && !onshapeRunning);
  const on = view?.state === 'on' && here;
  const damaged = view?.state === 'damaged' && here;
  const offer = backupOffered && !onshapeRunning && !(view?.state === 'on' && view.covers_finished);
  $('backup').hidden = !on && !damaged && !offer;
  $('backup-offer').hidden = !offer;
  // One question at a time: the offer says what would happen to the backup that is on.
  $('backup-on-state').hidden = !on || offer;
  $('backup-damaged').hidden = !damaged;
  const other = offer && view?.state === 'on';
  $('backup-replaces').hidden = !other;
  $('backup-replaces').textContent = other ? 'There is one such backup at a time. This one would replace the one into ' + plainFolder(view.output_dir) + '. The files there stay.' : '';
  if (!on) return;
  $('backup-text').textContent = backupText(view);
  $('backup-now').disabled = onshapeRunning;
}

async function backupRefresh() {
  try { backupView = await tauri.core.invoke('backup_status'); } catch (_) { return; }
  renderBackup();
}

// Called for the first and the last event of an export.
function backupEvent(ev) {
  if (ev.type === 'started') backupOffered = false;
  // With failed documents the export still ran to its end.
  else backupOffered = !!lastRequest?.allDocuments && (ev.state === 'done' || (ev.state === 'failed' && runView?.state === 'finished'));
  message($('backup-message'), '');
  return backupRefresh();
}

async function backupCommand(command, args) {
  message($('backup-message'), '');
  try {
    await invoke(command, args);
    return true;
  } catch (e) {
    message($('backup-message'), e?.message || String(e), true);
    return false;
  } finally {
    await backupRefresh();
  }
}

$('backup-every').value = 'week';
$('backup-on').addEventListener('click', async () => {
  if (await backupCommand('backup_on', { every: $('backup-every').value })) {
    backupOffered = false;
    renderBackup();
  }
});
$('backup-not-now').addEventListener('click', () => {
  backupOffered = false;
  renderBackup();
});
$('backup-off').addEventListener('click', () => backupCommand('backup_off'));
$('backup-now').addEventListener('click', async () => {
  await eventsReady;
  if (await backupCommand('backup_now') && $('onshape').hidden) show('onshape');
});

pageShown = renderBackup;
// Dates pass and drives come and go while the app is open.
setInterval(backupRefresh, 30000);
backupRefresh();
