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
}

// Changes by the person arrive here from every option; the scripts call updateOptions() for theirs.
$('o-more').addEventListener('change', updateOptions);
$('o-more').addEventListener('input', updateOptions);
updateOptions();
