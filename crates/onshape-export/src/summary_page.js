'use strict';
(function () {
  const data = JSON.parse(document.getElementById('data').textContent);
  const PAGE = 200;
  const STATES = {
    complete: 'Complete', end_mark: 'STEP file only up to the end mark', unchecked: 'Not checked yet', configurations: 'Not every configuration', shape: 'Shape only', failed: 'Failed', waiting: 'Not saved yet',
    older: 'Changed since it was saved', empty: 'Complete (empty, so no file)',
    not_saved: 'This kind is not saved', none: 'No tabs',
  };
  const KINDS = { part_studio: 'Part Studio', assembly: 'Assembly', drawing: 'Drawing', feature_studio: 'Feature Studio', variable_studio: 'Variable Studio', file: 'File', document: 'Details', version: 'Version' };
  const COLUMNS = [['d', 'Document'], ['t', 'Tab'], ['k', 'Kind'], ['s', 'State'], ['b', 'Size'], ['m', 'Saved'], ['f', 'Files']];
  const byId = id => document.getElementById(id);
  const make = (tag, text) => {
    const node = document.createElement(tag);
    if (text !== undefined) node.textContent = text;
    return node;
  };
  const size = bytes => {
    const units = ['bytes', 'KB', 'MB', 'GB', 'TB'];
    let n = 0;
    while (bytes >= 1000 && n < units.length - 1) { bytes /= 1000; n++; }
    return (n ? bytes.toFixed(bytes < 10 ? 1 : 0) : bytes) + ' ' + units[n];
  };
  const plural = (n, word) => n.toLocaleString('en-US') + ' ' + word + (n === 1 ? '' : 's');
  const rows = data.rows.map(row => {
    const kind = KINDS[row.k] || row.k.replace(/_/g, ' ');
    const state = STATES[row.s] || row.s;
    const names = row.f.map(file => file.n).join(' ');
    return { ...row, k: kind, state, names, text: [row.d, row.t, kind, state, row.r || '', names].join('\n').toLowerCase() };
  });
  const collator = new Intl.Collator('en', { numeric: true, sensitivity: 'base' });
  const value = (row, key) => key === 's' ? row.state : key === 'f' ? row.names : row[key];
  let sort = 'd';
  let down = false;
  let page = 0;
  let shown = rows;

  const fileList = files => {
    const list = make('ul');
    for (const file of files) {
      const item = make('li');
      const inside = make('bdi', file.n);
      // Only addresses beside this page are ever links.
      if (file.h && file.h.startsWith('./')) {
        const link = make('a');
        link.setAttribute('href', file.h);
        link.append(inside);
        item.append(link);
      } else {
        item.append(inside);
      }
      if (file.old) item.append(' (earlier version)');
      if (file.p && file.p.startsWith('./')) {
        const page = make('a', 'Read the history');
        page.setAttribute('href', file.p);
        item.append(' · ', page);
      }
      list.append(item);
    }
    return list;
  };
  const cell = (row, key, label) => {
    const td = make('td');
    td.setAttribute('data-label', label);
    if (key === 'd' || key === 't') {
      const name = make('bdi', row[key]);
      td.append(name);
    } else if (key === 's') {
      td.textContent = row.r ? row.state + ': ' + row.r : row.state;
    } else if (key === 'b') {
      td.textContent = row.f.length ? size(row.b) : '';
    } else if (key === 'f') {
      if (!row.f.length) return td;
      td.append(fileList(row.f));
    } else {
      td.textContent = row[key];
    }
    return td;
  };

  function render() {
    const pages = Math.max(1, Math.ceil(shown.length / PAGE));
    page = Math.min(page, pages - 1);
    byId('rows').replaceChildren(...shown.slice(page * PAGE, (page + 1) * PAGE).map(row => {
      const tr = make('tr');
      tr.setAttribute('data-state', row.s);
      tr.append(...COLUMNS.map(([key, label]) => cell(row, key, label)));
      return tr;
    }));
    byId('count').textContent = shown.length
      ? plural(shown.length, 'row') + '. Page ' + (page + 1) + ' of ' + pages + '.'
      : 'Nothing matches.';
    byId('previous').disabled = page === 0;
    byId('next').disabled = page >= pages - 1;
  }

  function update() {
    const words = byId('search').value.toLowerCase().split(/\s+/).filter(Boolean);
    const state = byId('filter').value;
    shown = rows.filter(row => (!state || row.s === state) && words.every(word => row.text.includes(word)));
    shown.sort((a, b) => {
      const x = value(a, sort);
      const y = value(b, sort);
      const order = sort === 'b' ? x - y : collator.compare(x, y);
      return (down ? -order : order) || collator.compare(a.d, b.d) || collator.compare(a.t, b.t);
    });
    page = 0;
    render();
  }

  // Documents that saved designs use and that are not in the backup. The only links of this page
  // that leave it, so only to Onshape's own addresses.
  const ONSHAPE = /^https:\/\/(?:[a-z0-9-]+\.)+onshape\.com\/documents\/[A-Za-z0-9/]+$/;
  const otherDocument = other => {
    const item = make('li');
    item.append(make('bdi', other.n || (other.o ? 'A document whose name isn’t known' : 'A document that isn’t in this backup')));
    if (other.o) item.append('. This backup has it only in part or at another revision');
    if (other.a) item.append('. Onshape didn’t let your account save it');
    item.append('. ');
    const links = other.u.filter(address => ONSHAPE.test(address)).slice(0, 5);
    links.forEach((address, n) => {
      const link = make('a', links.length > 1 ? 'Open in Onshape (' + (n + 1) + ')' : 'Open in Onshape');
      link.setAttribute('href', address);
      link.setAttribute('rel', 'noreferrer');
      item.append(link, ' ');
    });
    const designs = make('details');
    designs.append(make('summary', 'Used by ' + plural(other.d.length, 'design')));
    const list = make('ul');
    for (const design of other.d) {
      const row = make('li');
      if (design.d) row.append(make('bdi', design.d), ', ');
      row.append(make('bdi', design.t), fileList(design.f));
      list.append(row);
    }
    designs.append(list);
    item.append(designs);
    return item;
  };
  const others = data.others || [];
  if (others.length || data.unread) {
    byId('others').append(make('h2', 'Parts from other documents'));
  }
  if (others.length) {
    const list = make('ul');
    list.append(...others.map(otherDocument));
    byId('others').append(
      make('p', 'Some of your designs use parts from these documents. The STEP file of an assembly already has the shape of these parts. Only their own history is missing.'),
      list,
    );
  }
  if (data.unread) {
    byId('others').append(make('p', plural(data.unread, 'design') + ' could not be checked for parts from other documents: no history or list of parts is saved, or it can’t be read.'));
  }

  const headers = COLUMNS.map(([key, label]) => {
    const th = make('th');
    th.setAttribute('scope', 'col');
    const button = make('button', label);
    button.setAttribute('type', 'button');
    button.addEventListener('click', () => {
      down = sort === key && !down;
      sort = key;
      for (const [other, header] of headers) {
        header.setAttribute('aria-sort', other !== sort ? 'none' : down ? 'descending' : 'ascending');
      }
      update();
    });
    th.setAttribute('aria-sort', key === sort ? 'ascending' : 'none');
    th.append(button);
    return [key, th];
  });
  byId('columns').append(...headers.map(([, th]) => th));
  for (const [state, label] of Object.entries(STATES)) {
    if (!rows.some(row => row.s === state)) continue;
    const option = make('option', label + ' (' + rows.filter(row => row.s === state).length.toLocaleString('en-US') + ')');
    option.value = state;
    byId('filter').append(option);
  }
  byId('totals').textContent = plural(data.documents, 'document') + ', ' + plural(data.files, 'file') + ', ' + size(data.bytes)
    + '. Written on ' + data.written.slice(0, 10) + ' at ' + data.written.slice(11, 16) + ' UTC.';
  byId('note').textContent = data.note || '';
  byId('note').hidden = !data.note;
  byId('search').addEventListener('input', update);
  byId('filter').addEventListener('change', update);
  byId('tools').addEventListener('submit', event => event.preventDefault());
  byId('previous').addEventListener('click', () => { page--; render(); });
  byId('next').addEventListener('click', () => { page++; render(); });
  update();
})();
