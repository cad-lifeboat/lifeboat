'use strict';
// "Check a saved backup" screen: reads a folder and says which files are right, and
// what to do about the others. It needs no sign-in and changes nothing. Afterward it offers to make
// the missing pages to read the histories, which adds files beside them.
const CHECK_LIST_MAX = 200;
const CHECK_FAULTS = { missing: 'missing', size: 'not the size it was saved with', damaged: 'damaged' };
let checkRunning = false;
let checkListening = null;
// Says how far the running work is.
let checkProgress = null;
// What "Export again into this folder" asks for.
let checkAgain = null;
// The folder that "Make pages to read the histories" is for.
let checkPages = null;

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
      advice.push('Another export into this folder saves the missing ones, as they are in Onshape now.');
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
    advice.push('Another export into this folder with this version completes the histories of designs that did not change since.');
    if (!known && !advice.some(text => text.startsWith('Start an export'))) advice.push('Start an export of the same documents into this folder.');
  } else if (short && !bad.length) {
    advice.push('To get complete ones, export the same documents into a new folder.');
  }
  return { found: found.join(' '), notes: notes.join('\n'), advice: advice.join(' '), again };
}

// What became of the pages to read the histories.
function pagesWords(result) {
  const { histories, made, already_there: there, kept, not_made: failed, stopped } = result;
  const words = [];
  if (stopped) words.push('Stopped.');
  if (made) words.push(plural(made, 'page') + (made === 1 ? ' was' : ' were') + ' made. Each is beside its history, with a name that ends in .history.html. Open it in a web browser.');
  else if (!histories && !stopped) words.push('No saved histories were found.');
  else if (!failed.length && !stopped) words.push(result.folders_not_opened ? 'Every history that was found has its page already.' : 'Every history has its page already.');
  if (made && there) words.push(there + (there === 1 ? ' was' : ' were') + ' there already.');
  if (kept) words.push(plural(kept, 'page') + ' of your own ' + (kept === 1 ? 'was' : 'were') + ' left as ' + (kept === 1 ? 'it is.' : 'they are.'));
  if (failed.length) words.push(plural(failed.length, 'page') + ' could not be made.');
  if (result.folders_not_opened) words.push(plural(result.folders_not_opened, 'folder') + ' inside could not be opened.');
  if (result.overview_waits) words.push('The overview gets its links to the new pages with the next export into this folder.');
  return words.join(' ');
}

function clearCheck() {
  checkAgain = null;
  checkPages = null;
  message($('c-pages-text'), '');
  $('c-list').textContent = '';
  for (const id of ['c-list', 'c-again', 'c-notes', 'c-advice', 'c-pages', 'c-pages-hint']) $(id).hidden = true;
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
  // An interrupted rename still moves the files, so the pages wait for the next export.
  const lacking = result.rename_pending ? 0 : result.without_page || 0;
  checkPages = lacking ? folder : null;
  $('c-pages-hint').textContent = lacking
    ? lacking + (lacking === 1 ? ' saved history has' : ' saved histories have')
      + ' no page to read yet. A page lists every feature with its values and opens in a web browser. Making it needs no sign-in and adds one file beside each history.'
    : '';
  $('c-pages-hint').hidden = !lacking;
  $('c-pages').hidden = !lacking;
}

// One piece of work on a saved folder, with its progress and a way to stop it.
async function workOnFolder(command, folder, first, progress, done, failed) {
  checkRunning = true;
  $('c-progress').textContent = first;
  $('c-progress').hidden = false;
  $('c-choose').disabled = true;
  $('c-stop').hidden = false;
  $('c-stop').disabled = false;
  checkProgress = progress;
  try {
    // Subscribed at the first check, so that opening the page asks for nothing new.
    checkListening ||= listen('onshape-check', ({ checked, total }) => {
      if (checkRunning) $('c-progress').textContent = checkProgress(checked, total);
    });
    await checkListening;
    // Not through invoke(): long work shows its own progress.
    done(await tauri.core.invoke(command, { folder }));
  } catch (e) {
    failed(e?.message || String(e));
  } finally {
    checkRunning = false;
    $('c-progress').hidden = true;
    $('c-choose').disabled = false;
    $('c-stop').hidden = true;
  }
}

async function runCheck(folder) {
  clearCheck();
  $('c-folder').textContent = folder;
  $('c-folder').hidden = false;
  await workOnFolder('onshape_check', folder, 'Looking for the files…',
    (checked, total) => 'Checked ' + checked + ' of ' + plural(total, 'file') + '.',
    result => showCheck(folder, result),
    reason => message($('c-text'), reason, true));
}

async function makePages(folder) {
  $('c-pages').hidden = true;
  $('c-pages-hint').hidden = true;
  message($('c-pages-text'), '');
  // The button comes back when there is something left to try.
  const offer = () => {
    $('c-pages').hidden = false;
    $('c-pages-hint').hidden = false;
  };
  await workOnFolder('onshape_history_pages', folder, 'Looking for the histories…',
    (checked, total) => 'Looked at ' + checked + ' of ' + total + (total === 1 ? ' history.' : ' histories.'),
    result => {
      const failed = result.not_made;
      message($('c-pages-text'), pagesWords(result), failed.length ? 'error' : result.stopped || result.folders_not_opened ? undefined : 'ok');
      for (const page of failed.slice(0, CHECK_LIST_MAX)) $('c-list').appendChild(resultRow(page.file + ': ' + page.reason));
      if (failed.length > CHECK_LIST_MAX) $('c-list').appendChild(resultRow('And ' + (failed.length - CHECK_LIST_MAX) + ' more pages.'));
      if (failed.length) $('c-list').hidden = false;
      if (result.stopped) offer();
    },
    reason => {
      message($('c-pages-text'), reason, true);
      offer();
    });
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
$('c-pages').addEventListener('click', async () => {
  if (checkPages && !checkRunning) await makePages(checkPages);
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
