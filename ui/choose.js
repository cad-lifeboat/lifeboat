// "Choose documents": the account's documents, to export only some of them. Nothing is exported
// until "Export N documents". The list takes the place of the form. This script uses the page's
// helpers from app.js and run.js.
let picking = null; // While the list is open: { rows }, filled when the list has arrived.
let pickerReading = false; // Until the command that reads the list has returned.

// The browser needs a sign-in, or the list is being read.
listen('onshape-list', (ev) => {
  if (!picking || picking.rows) return;
  if (ev.type === 'sign_in_needed') $('o-docs-status').textContent = 'Sign in to Onshape in the browser window CAD Lifeboat opened. The list appears when you have.';
  else if (ev.text) message($('o-docs-status'), ev.text);
}).catch(console.error);

async function openPicker() {
  if (pickerReading || onshapeRunning) return;
  const open = picking = {};
  pickerReading = true;
  // Choosing documents is a choice among all of them.
  $('o-all').checked = true;
  updateScope();
  message($('o-message'), '');
  const startWasDisabled = $('o-start').disabled;
  $('o-start').disabled = true;
  $('o-pick').disabled = true;
  $('o-docs-body').hidden = true;
  $('o-docs-export').hidden = true;
  $('o-docs-search').value = '';
  $('o-docs-newest').checked = false;
  $('o-docs-list').replaceChildren();
  $('o-docs-cancel').textContent = 'Cancel';
  message($('o-docs-status'), 'Opening Onshape in the browser…');
  $('o-form').hidden = true;
  $('o-docs').hidden = false;
  $('o-docs-title').focus();
  try {
    // Not through invoke(): the dialog says what it waits for, and a sign-in may take long.
    // The company choice and the address are those of the export that follows.
    const { companyDocuments, address } = formRequest(true);
    const found = await tauri.core.invoke('onshape_list_documents', {
      outputDir: $('o-folder').value, slow: $('o-pace').value === 'slow',
      ...(companyDocuments ? { companyDocuments } : {}),
      ...(address ? { address } : {}),
    });
    if (picking === open) showDocuments(found);
  } catch (e) {
    if (picking === open) {
      message($('o-docs-status'), e?.message || String(e), true);
      $('o-docs-cancel').textContent = 'Close';
    }
  } finally {
    pickerReading = false;
    $('o-start').disabled = startWasDisabled;
    $('o-pick').disabled = false;
  }
}

function showDocuments(found) {
  picking.rows = found.documents.map((entry) => {
    const li = document.createElement('li');
    const label = document.createElement('label');
    const box = document.createElement('input');
    box.type = 'checkbox';
    box.checked = true;
    box.value = entry.id;
    const name = document.createElement('span');
    name.className = 'name';
    name.textContent = entry.name;
    label.append(box, name);
    if (typeof entry.saved === 'boolean') {
      const saved = document.createElement('span');
      saved.className = 'note-saved';
      saved.textContent = entry.saved ? 'Has saved files' : 'Nothing saved yet';
      label.append(saved);
    }
    li.append(label);
    return { id: entry.id, li, box, search: searchable(entry.name), modified: entry.modified || '' };
  });
  const count = picking.rows.length;
  rememberOwned(formRequest(true), count);
  message($('o-docs-status'), (count ? '' : 'No documents were found on ' + ($('o-address').value.trim() || 'cad.onshape.com') + '.') + notOpenedText(found));
  $('o-docs-body').hidden = !count;
  $('o-docs-export').hidden = !count;
  $('o-docs-newest-field').hidden = !picking.rows.some(row => row.modified);
  orderDocuments();
  filterDocuments();
  if (count && !$('onshape').hidden && !$('o-docs').hidden) $('o-docs-search').focus();
}

function searchable(text) {
  return text.normalize('NFC').toLocaleLowerCase();
}

// Onshape's order, or the most recently changed first. Documents without a date come last.
function orderDocuments() {
  const rows = [...picking.rows];
  if ($('o-docs-newest').checked) rows.sort((a, b) => (a.modified < b.modified ? 1 : a.modified > b.modified ? -1 : 0));
  const list = $('o-docs-list');
  const items = document.createDocumentFragment();
  for (const row of rows) items.append(row.li);
  list.replaceChildren(items);
}

function filterDocuments() {
  const wanted = searchable($('o-docs-search').value.trim());
  for (const row of picking.rows) row.li.hidden = !row.search.includes(wanted);
  $('o-docs-check').textContent = wanted ? 'Check shown' : 'Check all';
  $('o-docs-uncheck').textContent = wanted ? 'Uncheck shown' : 'Uncheck all';
  countDocuments();
}

function countDocuments() {
  const { rows } = picking;
  const chosen = rows.filter(row => row.box.checked).length;
  const shown = rows.filter(row => !row.li.hidden).length;
  $('o-docs-count').textContent = chosen + ' of ' + plural(rows.length, 'document') + ' chosen'
    + ($('o-docs-search').value.trim() ? ', ' + shown + ' shown' : '') + '.'
    + (chosen ? ' Takes ' + roughTime(chosen) + '.' : '');
  $('o-docs-export').textContent = 'Export ' + plural(chosen, 'document');
  $('o-docs-export').disabled = !chosen;
}

// Back to the form.
function hidePicker() {
  picking = null;
  $('o-docs').hidden = true;
  $('o-docs-list').replaceChildren();
  $('o-form').hidden = false;
}

function checkShown(checked) {
  if (!picking?.rows) return;
  for (const row of picking.rows) if (!row.li.hidden) row.box.checked = checked;
  countDocuments();
}

async function closePicker() {
  if (!picking) return;
  const reading = !picking.rows && pickerReading;
  hidePicker();
  if (reading) {
    try { await invoke('onshape_stop'); } catch (e) { message($('o-message'), e?.message || String(e), true); }
  }
  // The button stays disabled until the reading of the list has ended.
  $($('o-pick').disabled ? 'o-all' : 'o-pick').focus();
}

$('o-pick').addEventListener('click', openPicker);
$('o-docs-cancel').addEventListener('click', closePicker);
// Escape closes the list, and only the list: the screen stays.
$('o-docs').addEventListener('keydown', (e) => {
  if (e.key !== 'Escape') return;
  e.preventDefault();
  return closePicker();
});
$('o-docs-search').addEventListener('input', () => { if (picking?.rows) filterDocuments(); });
$('o-docs-check').addEventListener('click', () => checkShown(true));
$('o-docs-uncheck').addEventListener('click', () => checkShown(false));
$('o-docs-list').addEventListener('change', () => { if (picking?.rows) countDocuments(); });
$('o-docs-newest').addEventListener('change', () => { if (picking?.rows) orderDocuments(); });

$('o-docs-export').addEventListener('click', () => {
  if (!picking?.rows || onshapeRunning) return;
  // The unchecked ones are remembered, so a document made later counts as checked.
  const skip = picking.rows.filter(row => !row.box.checked).map(row => row.id);
  if (skip.length === picking.rows.length) return;
  const newest = !$('o-docs-newest-field').hidden && $('o-docs-newest').checked;
  hidePicker();
  return startOnshape({
    ...formRequest(true),
    ...(skip.length ? { skipDocuments: skip } : {}),
    ...(newest ? { newestFirst: true } : {}),
  });
});
