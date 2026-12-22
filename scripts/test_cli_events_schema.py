"""The event table in docs/cli.md and docs/cli-events.schema.json must agree."""
import json
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[1]


def table_events():
    text = (ROOT / 'docs/cli.md').read_text(encoding='utf-8')
    section = text.split('## JSON output', 1)[1].split('\n## ', 1)[0]
    events = {}
    for line in section.splitlines():
        match = re.match(r'\| `(\w+)` \| (.*) \|$', line)
        if not match:
            continue
        name, cell = match.groups()
        required, optional = set(), set()
        for field in re.findall(r'`(\w+)`', cell):
            # A field is optional when the cell says it appears only sometimes.
            if re.search(r'`%s`( appears|\s*\((?:string|object); only)' % field, cell):
                optional.add(field)
            else:
                required.add(field)
        events[name] = (required, optional)
    return events


def schema_events():
    schema = json.loads((ROOT / 'docs/cli-events.schema.json').read_text(encoding='utf-8'))
    events = {}
    for branch in schema['oneOf']:
        name = branch['properties']['type']['const']
        fields = set(branch['properties']) - {'type'}
        required = set(branch['required']) - {'type'}
        events[name] = (required, fields - required)
    return events


class CliEventsSchema(unittest.TestCase):
    def test_same_event_types(self):
        self.assertEqual(set(table_events()), set(schema_events()))

    def test_same_fields(self):
        table, schema = table_events(), schema_events()
        for name in table:
            self.assertEqual(table[name][0] | table[name][1],
                             schema[name][0] | schema[name][1], name)

    def test_same_required_fields(self):
        table, schema = table_events(), schema_events()
        for name in table:
            self.assertEqual(table[name][0], schema[name][0], name)

    def test_additional_properties_are_not_forbidden(self):
        schema = json.loads((ROOT / 'docs/cli-events.schema.json').read_text(encoding='utf-8'))
        for branch in schema['oneOf']:
            self.assertNotEqual(branch.get('additionalProperties'), False)


if __name__ == '__main__':
    unittest.main()
