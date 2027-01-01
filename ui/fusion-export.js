// Start a Fusion export from this page, and stop it. Fusion does the export; fusion-run.js
// shows it, also after CAD Lifeboat was closed in the meantime.

const FUSION_FOLDER_KEY = 'fusion-folder';
try { $('f-folder').value = localStorage.getItem(FUSION_FOLDER_KEY) || ''; } catch (_) {}
showFolder('f');

function fusionStartMessage(text, kind, started = true) {
  message($('f-export-message'), besideStart(text, started), kind);
  return folderMessage('f', text);
}

$('f-choose').addEventListener('click', async () => {
  let folder;
  try {
    folder = await invoke('choose_folder', { start: $('f-folder').value || null, title: 'Choose where to save your Fusion designs' });
  } catch (error) {
    message($('f-export-message'), String(error), 'error');
    return;
  }
  if (!folder) return;
  $('f-folder').value = folder;
  showFolder('f');
  fusionStartMessage('');
  const problem = await saveFolderProblem(folder);
  if ($('f-folder').value !== folder) return;
  if (problem) fusionStartMessage(problem, 'error', false);
  else try { localStorage.setItem(FUSION_FOLDER_KEY, folder); } catch (_) {}
});

$('f-start').addEventListener('click', async () => {
  const button = $('f-start'), outputDir = $('f-folder').value;
  if (button.disabled) return;
  if (!outputDir) {
    fusionStartMessage('Choose where to save, then click Start export.', 'error');
    $('f-choose').focus();
    return;
  }
  button.disabled = true;
  fusionStartMessage('');
  setText('fv-message', '');
  try {
    await invoke('fusion_export_start', { outputDir });
    await pollFusion();
  } catch (error) {
    if (fusionStartMessage(String(error), 'error')) $('f-choose').focus();
  } finally {
    button.disabled = false;
  }
});

$('fv-stop').addEventListener('click', async () => {
  $('fv-stop').disabled = true;
  let stopped;
  try {
    stopped = await invoke('fusion_export_stop');
  } catch (error) {
    setText('fv-message', String(error));
    $('fv-stop').disabled = false;
    return;
  }
  if (stopped?.withdrawn) {
    // Fusion never took it: there is no export to show, and no result to wait for.
    fusionMine = null;
    fusionViewClose();
    layoutPage();
    $('fusion').querySelector('h1, h2').focus();
    message($('f-export-message'), 'The export was not started.');
    return;
  }
  if (fusionMine) fusionMine = { ...fusionMine, stopping: true };
  fusionRun();
});
