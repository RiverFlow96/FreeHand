"""Independent stable snapshot fingerprint tests."""
import hashlib
import json
import os
import random

import pytest
from freehand import gitgraph_state

@pytest.mark.parametrize("scope,limit,expected,error",[
    ("all","0001",None,None),
    ("current","1000","a"*64,None),
    ("all","1001",None,"Commit graph limit must be between 1 and 1000."),
    ("all","-1",None,"Invalid commit graph limit."),
    ("all","١٢",None,"Invalid commit graph limit."),
    ("x","1",None,"Invalid history scope."),
    ("all","2","A"*64,"Invalid graph snapshot."),
])
def test_query_contract(scope, limit, expected, error):
    actual=gitgraph_state.validate_query(scope,limit,expected)
    assert actual == ({"error":error} if error else {"limit":int(limit)})

def test_snapshot_fingerprint_keeps_original_bytes():
    if os.getenv("RUST_ANYTHING_MODE") == "new":
        assert gitgraph_state.state_fingerprint.__module__.startswith("gitgraph_state_rs")
    rng=random.Random(42627)
    alphabet=['a','é','文','😀','"','\\','\n','\r','\t','\x7f','\0','\b','\f']
    for i in range(120):
        fields=[''.join(rng.choices(alphabet,k=rng.randint(0,60))) for _ in range(5)]
        shallow=bool(i%2)
        boundary=rng.randbytes(i)
        expected=hashlib.sha256(json.dumps([*fields,shallow]).encode()+boundary).hexdigest()
        assert gitgraph_state.state_fingerprint(*fields,shallow,boundary)==expected

def test_snapshot_surrogateescape():
    root="/repo/\udcffname"
    expected=hashlib.sha256(json.dumps([root,"all","","","",False]).encode()).hexdigest()
    assert gitgraph_state.state_fingerprint(root,"all","","","",False,b"")==expected
