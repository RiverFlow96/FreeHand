"""Layout remains deterministic and draws one parent edge per real relationship."""
import shutil
import subprocess
from pathlib import Path

import pytest


def test_layout():
    node = shutil.which("node")
    if not node:
        pytest.skip("Node is required for JavaScript layout test")
    script = Path(__file__).resolve().parents[1] / "src/freehand/web/git-graph.js"
    subprocess.run([node, "-e", """
const assert = require('node:assert/strict');
require(process.argv[1]);
const graph = [
  {oid: 'm', parents: ['a','b','c']},
  {oid: 'c', parents: ['r']},
  {oid: 'b', parents: ['r']},
  {oid: 'a', parents: ['r']},
  {oid: 'r', parents: []},
];
const {rows, width, pending} = FreehandGitGraph.layout(graph);
assert(width >= 3);
assert.deepEqual(pending, []);
for (let i = 0; i < graph.length; i++)
  assert.deepEqual(rows[i].edges.filter(e => e.type === 'parent').map(e => e.oid), graph[i].parents);
assert.deepEqual(FreehandGitGraph.layout(graph), FreehandGitGraph.layout(graph));
assert.deepEqual(FreehandGitGraph.layout(graph.slice(0, 2)).rows, rows.slice(0,2));
assert.equal(rows.at(-1).edges.filter(e => e.type === 'incoming').length, 1);
""", str(script)], check=True)
