'use strict';
// "Check a saved backup" screen: reads a folder and says which files are right, and
// what to do about the others. It needs no sign-in and changes nothing.
const CHECK_LIST_MAX = 200;
const CHECK_FAULTS = { missing: 'missing', size: 'not the size it was saved with', damaged: 'damaged' };
let checkRunning = false;
let checkListening = null;
// What "Export again into this folder" asks for.
let checkAgain = null;

// The document and tab are only told apart when the file name can be read in one way.
function checkName(bad) {
  const base = bad.file.split(/[\\/]/).pop();
  const stem = base.replace(/\.(onshape-bundle|step|pdf|x_t)$/i, '');
  const parts = stem.replace(/ \(\d+\)$/, '').split(' - ');
  // In a document's own folder, the file name leaves the document's name out.
  if (bad.uploaded || stem === base || base !== bad.file || parts.length !== 2) return bad.file;
  return 'Document “' + parts[0] + '”, tab “' + parts[1] + '”, file ' + bad.file;
}

// A partial check can say what was checked, but cannot give the whole backup a clean result.
function checkComplete(result) {
  return result.list === 'read' && !result.lists_unreadable && !result.stopped
    && result.checked === result.total && !result.not_checked && !result.folders_not_opened;
}

// The result of a check in plain words: what was found, what that means, and whether an export
// into this folder helps.
function checkWords(result, known) {
  const { list, total, checked, bad, moved, stopped } = result;
  const listed = list === 'read';
  const right = checked - bad.length;
  const missing = bad.filter(file => file.fault === 'missing').length;
  const short = result.short_histories || 0;
  const found = [];
  const unreadable = list === 'unreadable' || result.lists_unreadable;
  if (unreadable) found.push('A list of saved files could not be read. Not everything could be checked.');
  if (stopped) found.push('Stopped after ' + checked + ' of ' + plural(total, 'file') + '.');
  if (!total && !stopped) {
    if (unreadable) found.push('Checked 0 files.');
    else found.push(listed ? 'The list of saved files in this folder is empty.'
      : 'No saved files that can be checked were found. Choose the folder that the export saved into.');
  } else if (checked && !bad.length && short) {
    found.push('Checked ' + plural(checked, 'file') + '. None is missing or damaged.');
  } else if (checked && !bad.length) {
    found.push(checkComplete(result)
      ? (checked === 1 ? 'The file is right.' : 'All ' + checked + ' files are right.')
      : 'Checked ' + plural(checked, 'file') + '; ' + right + (right === 1 ? ' is' : ' are') + ' right.');
  } else if (bad.length) {
    found.push(right + ' of ' + plural(checked, 'file') + (right === 1 ? ' is' : ' are') + ' right.');
    if (missing) found.push(missing + (missing === 1 ? ' is' : ' are') + ' missing.');
    const damaged = bad.length - missing;
    if (damaged) found.push(damaged + (damaged === 1 ? ' is' : ' are') + ' damaged.');
  }

  if (short) {
    found.push(short + (short === 1 ? ' design history is' : ' design histories are')
      + ' incomplete: an earlier version of CAD Lifeboat left out how the design looks after its last step.');
  }

  const notes = [];
  const older = result.short_older_histories || 0;
  if (older) {
    notes.push(older + (older === 1 ? ' history of an earlier revision lacks' : ' histories of earlier revisions lack')
      + ' how the design looks after its last step. A later history of the same design is in this folder.');
  }
  if (listed) {
    notes.push('Checked against the export’s list of saved files. Files that are not on it are not checked.');
  } else {
    notes.push((list === 'unreadable' ? 'The list of saved files in this folder cannot be read.' : 'This folder has no list of saved files.')
      + ' So this check looks only at how the .onshape-bundle, STEP, PDF, and Parasolid files are built. It cannot tell whether a file is missing, or has the size it was saved with.');
  }
  if (result.lists_unreadable) notes.push(plural(result.lists_unreadable, 'additional list') + ' of saved files could not be read. Not everything could be checked.');
  if (result.not_checked) notes.push(plural(result.not_checked, 'other file') + (result.not_checked === 1 ? ' was' : ' were') + ' not checked.');
  if (result.folders_not_opened) notes.push(plural(result.folders_not_opened, 'folder') + ' inside could not be opened.');
  if (moved) notes.push('This folder was moved or copied after the export. The files were checked where they are now.');
  if (result.rename_pending) notes.push('A rename was interrupted. Exporting into this folder again finishes it.');

  const advice = [];
  let again = false;
  if (bad.length && listed) {
    const replaced = bad.filter(file => file.replaced);
    if (replaced.length) {
      again = !!known;
      advice.push('Export again into this folder saves the missing ones, as they are in Onshape now.');
      if (replaced.length > missing) advice.push('A damaged file stays, and its new copy gets a new name.');
      if (!known) advice.push('Start an export of the same documents into this folder.');
    }
    if (replaced.length < bad.length) {
      advice.push('An export keeps the files marked “move it first”. Move them out of the folder (do not delete them), then export again.');
    }
  } else if (bad.length) {
    advice.push('To get good copies, export the same documents into a new folder.');
  }
  if (short && listed) {
    again = !!known;
    advice.push('Export again into this folder with this version completes the histories of designs that did not change since.');
    if (!known && !advice.some(text => text.startsWith('Start an export'))) advice.push('Start an export of the same documents into this folder.');
  } else if (short && !bad.length) {
    advice.push('To get complete ones, export the same documents into a new folder.');
  }
  return { found: found.join(' '), notes: notes.join('\n'), advice: advice.join(' '), again };
}

function clearCheck() {
  checkAgain = null;
  $('c-list').textContent = '';
  for (const id of ['c-list', 'c-again', 'c-notes', 'c-advice']) $(id).hidden = true;
  message($('c-text'), '');
}

function showCheck(folder, result) {
  const request = knownRequest(folder);
  const words = checkWords(result, request);
  message($('c-text'), words.found, result.bad.length ? 'error' : !checkComplete(result) || !result.checked || result.short_histories ? undefined : 'ok');
  for (const [id, text] of [['c-notes', words.notes], ['c-advice', words.advice]]) {
    $(id).textContent = text;
    $(id).hidden = !text;
  }
  for (const bad of result.bad.slice(0, CHECK_LIST_MAX)) {
    const move = result.list === 'read' && !bad.replaced ? ' (move it first)' : '';
    $('c-list').appendChild(resultRow(checkName(bad) + ': ' + CHECK_FAULTS[bad.fault] + move));
  }
  if (result.bad.length > CHECK_LIST_MAX) $('c-list').appendChild(resultRow('And ' + (result.bad.length - CHECK_LIST_MAX) + ' more.'));
  $('c-list').hidden = !result.bad.length;
  checkAgain = words.again ? request : null;
  $('c-again').hidden = !checkAgain;
}

async function runCheck(folder) {
  checkRunning = true;
  clearCheck();
  $('c-folder').textContent = folder;
  $('c-folder').hidden = false;
  $('c-progress').textContent = 'Looking for the files…';
  $('c-progress').hidden = false;
  $('c-choose').disabled = true;
  $('c-stop').hidden = false;
  $('c-stop').disabled = false;
  try {
    // Subscribed at the first check, so that opening the page asks for nothing new.
    checkListening ||= listen('onshape-check', ({ checked, total }) => {
      if (checkRunning) $('c-progress').textContent = 'Checked ' + checked + ' of ' + plural(total, 'file') + '.';
    });
    await checkListening;
    // Not through invoke(): a long check shows its own progress.
    showCheck(folder, await tauri.core.invoke('onshape_check', { folder }));
  } catch (e) {
    message($('c-text'), e?.message || String(e), true);
  } finally {
    checkRunning = false;
    $('c-progress').hidden = true;
    $('c-choose').disabled = false;
    $('c-stop').hidden = true;
  }
}

$('c-choose').addEventListener('click', async () => {
  if (checkRunning) return;
  const folder = await invoke('choose_folder', { start: $('o-folder').value || null, title: 'Choose the backup folder to check' });
  if (folder && !checkRunning) await runCheck(folder);
});
$('c-stop').addEventListener('click', async () => {
  $('c-stop').disabled = true;
  await invoke('onshape_check_stop');
});
$('c-again').addEventListener('click', () => {
  const request = checkAgain;
  if (!request) return;
  if (onshapeRunning) {
    message($('c-text'), 'An export is already running. Wait for it to finish, or stop it.', true);
    return;
  }
  clearCheck();
  show('onshape');
  return startOnshape(request);
});
