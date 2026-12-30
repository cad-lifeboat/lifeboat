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
    all && $('o-linked').checked && 'documents my designs use',
    $('o-versions').value && 'named versions',
    !step && 'no STEP',
    step && $('o-shape-formats').value === 'step,parasolid' && 'Parasolid',
    step && $('o-configurations').checked && 'configurations',
    !drawings && 'no drawings',
    drawings && extra,
    $('o-folders').checked !== foldersShown && ($('o-folders').checked ? 'folders on' : 'folders off'),
    $('o-pace').value === 'slow' && 'slower speed',
    !$('o-wait').checked && 'no carrying on',
    !$('o-sign-in').checked && 'sign in yourself',
  ].filter(Boolean);
}

function updateOptions() {
  const step = $('o-step').checked, drawings = $('o-drawings').checked;
  for (const id of ['o-step-field', 'o-shape-formats', 'o-shape-formats-hint']) $(id).hidden = !step;
  for (const id of ['o-drawing-formats', 'o-drawing-formats-hint']) $(id).hidden = !drawings;
  // Without the menu beside it, the name says what the checkbox saves.
  $('o-step-name').textContent = step ? 'Shapes as' : 'Shapes as STEP files';
  $('o-drawings-name').textContent = drawings ? 'Drawings as' : 'Drawings as PDF files';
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

// Measured on one real account: about 7 Part Studios and 1.4 assemblies per document, 27 seconds for
// the STEP file of each. Onshape gives out about 90 STEP files a day, those of assemblies included,
// beside about 100 feature histories.
const STUDIOS = 7, SHAPES = 8.4, STEP_SECONDS = 27, STEPS_A_DAY = 90, HISTORIES_A_DAY = 100;

function roughTime(documents) {
  const about = (n, unit) => n + ' ' + unit + (n === 1 ? '' : 's');
  const tabs = documents * STUDIOS, shapes = documents * SHAPES, step = $('o-step').checked;
  const hours = shapes * STEP_SECONDS / 3600;
  // Both go on side by side, so the slower one decides.
  const days = Math.ceil(Math.max(tabs / HISTORIES_A_DAY, step ? shapes / STEPS_A_DAY : 0));
  if (days <= 1) return !step ? 'less than an hour' : 'roughly ' + (hours < 1 ? about(Math.max(5, Math.ceil(hours * 12) * 5), 'minute') : about(Math.round(hours), 'hour'));
  // Without carrying on after a break, the export ends at Onshape's limit.
  if (!$('o-wait').checked) return 'more than one export, because Onshape allows only so many files a day';
  return 'roughly ' + about(days, 'day') + ', because Onshape allows only so many files a day';
}

const listed = items => items.length > 2 ? items.slice(0, -1).join(', ') + ', and ' + items[items.length - 1] : items.join(' and ');

// The band at the top: what will be saved, how many documents, and roughly how long it takes.
function showOwned() {
  const all = $('o-all').checked, request = formRequest(all);
  const links = all ? 0 : new Set(request.links.map(link => link.trim()).filter(Boolean)).size;
  const formats = { 'pdf,dwg': 'PDF and DWG', 'pdf,dxf': 'PDF and DXF', 'pdf,dwg,dxf': 'PDF, DWG, and DXF' }[request.drawingFormats] || 'PDF';
  $('o-band-title').textContent = all ? 'Save all your documents' : 'Save documents by link';
  const files = ['feature histories', request.step && 'STEP files', request.step && request.shapeFormats && 'Parasolid files', request.drawings && 'drawings as ' + formats, 'studios', 'uploaded files'].filter(Boolean);
  const more = [request.companyDocuments && 'company documents', request.allWorkspaces && 'other workspaces', request.linkedDocuments && 'documents your designs use', request.versions && 'named versions', request.configurations && 'every configuration'].filter(Boolean);
  $('o-band-what').textContent = 'You get ' + listed(files) + '.' + (more.length ? ' Also ' + listed(more) + '.' : '');
  const known = all && readOwned(request);
  const count = (n, what) => n + ' ' + what + (n === 1 ? '' : 's');
  const upper = text => text[0].toUpperCase() + text.slice(1);
  if (known) {
    $('o-count').textContent = count(known.documents, 'document');
    $('o-owned').textContent = upper(roughTime(known.documents)) + '. Counted ' + new Date(known.at).toLocaleDateString([], { month: 'long', day: 'numeric' }) + (request.companyDocuments ? ', with those of your company or school' : '') + '.';
  } else if (all) {
    $('o-count').textContent = 'Counted after you sign in';
    $('o-owned').textContent = 'A large account can take several days. Choose documents shows the number and a rough time before you start.';
  } else {
    $('o-count').textContent = links ? count(links, 'link') : 'No links yet';
    $('o-owned').textContent = links ? upper(roughTime(links)) + '.' : 'Paste one or more below, or check All documents I own.';
  }
}

// Somebody who has not exported from Onshape yet most likely wants everything. Later the page opens
// for links, as before: an earlier choice of some documents must not become all of them.
function firstChoice() {
  $('o-all').checked = !storedRequests().length && !readUnfinished();
  updateScope();
}
firstChoice();

// Changes by the person arrive here from every option; the scripts call updateOptions() for theirs.
for (const id of ['o-more', 'o-files-card', 'o-pace-card']) {
  $(id).addEventListener('change', updateOptions);
  $(id).addEventListener('input', updateOptions);
}

// The other cards stand beside the first one while More options is open.
$('o-more').addEventListener('toggle', () => $('page').classList.toggle('options-open', $('o-more').open));

// While the options scroll by on a small window, the band shrinks to its title and Start (style.css).
// The space it gives up stays below it, so that nothing on the page jumps.
function shrinkBand() {
  const band = $('o-band'), scrolled = band.getBoundingClientRect().top <= 0 && window.scrollY > 0;
  if (scrolled === band.classList.contains('scrolled')) return;
  band.style.marginBottom = '';
  const full = band.offsetHeight;
  band.classList.toggle('scrolled', scrolled);
  if (scrolled) band.style.marginBottom = 14 + full - band.offsetHeight + 'px';
}
window.addEventListener('scroll', shrinkBand, { passive: true });
window.addEventListener('resize', () => {
  $('o-band').classList.remove('scrolled');
  $('o-band').style.marginBottom = '';
  shrinkBand();
});
