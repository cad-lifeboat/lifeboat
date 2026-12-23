// The start page of Onshape: an option that does not apply to the choice above it is hidden and keeps
// its value, and the closed "More options" names what differs from the default. This script uses the
// page's helpers from app.js.

// The options that differ from the default and apply, by short names, in the order of the page.
function changedOptions() {
  const all = $('o-all').checked;
  const step = $('o-step').checked;
  const drawings = $('o-drawings').checked;
  const extra = { 'pdf,dwg': 'DWG', 'pdf,dxf': 'DXF', 'pdf,dwg,dxf': 'DWG and DXF' }[$('o-drawing-formats').value];
  return [
    all && $('o-company').checked && 'company documents',
    all && $('o-address').value.trim() && 'Onshape address',
    all && $('o-workspaces').checked && 'other workspaces',
    $('o-versions').value && 'named versions',
    !step && 'no STEP',
    step && $('o-shape-formats').value === 'step,parasolid' && 'Parasolid',
    step && $('o-configurations').checked && 'configurations',
    !drawings && 'no drawings',
    drawings && extra,
    $('o-folders').checked !== foldersShown && ($('o-folders').checked ? 'folders on' : 'folders off'),
    $('o-pace').value === 'slow' && 'slower speed',
    !$('o-wait').checked && 'no carrying on',
  ].filter(Boolean);
}

function updateOptions() {
  $('o-step-field').hidden = !$('o-step').checked;
  $('o-drawings-field').hidden = !$('o-drawings').checked;
  const names = changedOptions();
  $('o-more-changed').textContent = names.length ? ': ' + names.length + ' changed (' + names.join(', ') + ')' : '';
  showOwned();
}

// How many documents the account has is known once a list of them was read, by "Choose documents"
// or by an export. The last count is kept, and used only for the choices it was made with.
const OWNED_KEY = 'onshape-owned';
const ownedFor = r => (r.address || '').toLowerCase() + (r.companyDocuments ? ' +company' : '');

function rememberOwned(request, documents) {
  if (!(documents > 0)) return;
  try {
    localStorage.setItem(OWNED_KEY, JSON.stringify({ of: ownedFor(request), documents, at: Date.now() }));
  } catch (_) {}
  showOwned();
}

function readOwned(request) {
  try {
    const known = JSON.parse(localStorage.getItem(OWNED_KEY));
    return known?.of === ownedFor(request) && Number.isInteger(known.documents) && known.documents > 0 && !isNaN(new Date(known.at)) ? known : null;
  } catch (_) {
    return null;
  }
}

// Measured on one real account: about 6 Part Studios per document, 27 seconds for the STEP file of
// each, and about 100 feature histories a day before Onshape asks for a break.
const STUDIOS = 6, STEP_SECONDS = 27, HISTORIES_A_DAY = 100;

function roughTime(documents) {
  const about = (n, unit) => n + ' ' + unit + (n === 1 ? '' : 's');
  const hours = documents * STUDIOS * STEP_SECONDS / 3600;
  const shapes = hours < 1 ? about(Math.max(5, Math.ceil(hours * 12) * 5), 'minute') : hours < 36 ? about(Math.round(hours), 'hour') : about(Math.round(hours / 24), 'day');
  const days = documents * STUDIOS / HISTORIES_A_DAY;
  if (days <= 1) return 'roughly ' + shapes;
  const histories = about(Math.ceil(days), 'day') + ' for all feature histories';
  // Without carrying on after a break, the export ends at Onshape's limit.
  if (!$('o-wait').checked) return $('o-step').checked ? 'roughly ' + shapes + ' for all shapes' : 'more than one export, because Onshape asks for a break';
  return 'roughly ' + ($('o-step').checked ? shapes + ' for all shapes, and ' : '') + histories;
}

const ownedHint = 'Choose documents counts them after you sign in, says roughly how long they take, and lets you pick fewer.';
function showOwned() {
  const request = formRequest(true);
  const known = readOwned(request);
  const day = known && new Date(known.at).toLocaleDateString([], { month: 'long', day: 'numeric' });
  $('o-owned').textContent = (known
    ? known.documents + (known.documents === 1 ? ' document' : ' documents') + (request.companyDocuments ? ' with those of your company or school' : '') + ', counted ' + day + ': ' + roughTime(known.documents) + '. To pick fewer, use Choose documents.'
    : ownedHint) + ' To paste links instead, uncheck this.';
}

// Somebody who has not exported from Onshape yet most likely wants everything. Later the page opens
// for links, as before: an earlier choice of some documents must not become all of them.
function firstChoice() {
  if (storedRequests().length || readUnfinished()) $('o-all').checked = false;
  updateScope();
}
firstChoice();

// Changes by the person arrive here from every option; the scripts call updateOptions() for theirs.
$('o-more').addEventListener('change', updateOptions);
$('o-more').addEventListener('input', updateOptions);
