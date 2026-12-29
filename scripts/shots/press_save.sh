#!/bin/bash
# Presses Save in Chrome's own "Save password?" prompt on a Mac, like a person, and photographs it first.
#   press_save.sh <folder> <file to write afterwards>
set -u
mkdir -p "$1"
for i in $(seq 60); do
  said=$(osascript -l JavaScript - 2>&1 <<'JS'
function run() {
  const chrome = Application('System Events').processes.whose({ name: 'Google Chrome' });
  const seen = [];
  function look(e, deep) {
    let kids = [];
    try { kids = e.uiElements(); } catch (x) { return null; }
    for (const k of kids) {
      let role = '', name = '';
      try { role = k.role(); } catch (x) {}
      if (role === 'AXWebArea') continue;
      if (role === 'AXButton') {
        try { name = k.title() || k.description() || ''; } catch (x) {}
        seen.push(name);
        if (name === 'Save') return k;
      }
      const found = deep > 0 ? look(k, deep - 1) : null;
      if (found) return found;
    }
    return null;
  }
  for (let p = 0; p < chrome.length; p++) {
    for (const w of chrome[p].windows()) {
      const save = look(w, 9);
      if (save) { save.actions.byName('AXPress').perform(); return 'pressed'; }
    }
  }
  return 'not yet, buttons: ' + seen.join(', ');
}
JS
)
  echo "$said"
  if [ "$said" = pressed ]; then sleep 2; screencapture -x "$1/save-prompt-mac-after.png"; echo pressed > "$2"; exit 0; fi
  screencapture -x "$1/save-prompt-mac.png"
  sleep 2
done
exit 1
