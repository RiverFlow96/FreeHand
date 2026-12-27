"""Check the actual provider and trace use without a model or network."""
import copy
import importlib.util
import os
import shutil

import pytest

from freehand.runtime import cache_points, calltrace, providers


def test_cache_limit_and_original_unchanged():
    items=[
        {"role":"user","content":[{"type":"text","text":"one"}]},
        {"role":"assistant","content":[{"type":"thinking","signature":"fixture"}]},
        {"role":"user","content":[{"type":"text","text":"three"}]},
        {"role":"assistant","content":[{"type":"text","text":"already","cache_control":{"type":"ephemeral"}}]},
        {"role":"system","content":[{"type":"text","text":"system"}]},
        {"role":"user","content":[{"type":"text","text":"six"}]},
        {"role":"assistant","content":[{"type":"text","text":"final"}]},
    ]
    orig=copy.deepcopy(items)
    points=providers.Anthropic.cache_points([2,3,4,7,7],items)
    assert points==[2,5]
    marked=calltrace.mark_cache_points(items,points)
    assert items==orig
    assert [i for i,m in enumerate(marked) if m["content"][-1].get("cache_control")]==[2,3,5]
    assert calltrace.mark_cache_points(items,None) is items
    assert providers.Anthropic.cache_points([1,3,7],marked)==[]


def test_negative_mark_and_bounds():
    items=[{"role":"user","content":[{"type":"text","text":"a"}]}]
    result=calltrace.mark_cache_points(items,[-1])
    assert result[0]["content"][0]["cache_control"]=={"type":"ephemeral"}
    assert items[0]["content"][0]=={"type":"text","text":"a"}
    with pytest.raises(ValueError,match="out of range"):
        cache_points.mark_cache_points(items,[1])
    with pytest.raises(ValueError,match="nonempty content"):
        cache_points.mark_cache_points([{"content":[]}],[0])


def test_strict_bridge():
    if os.environ.get("RUST_ANYTHING_MODE")=="new":
        assert cache_points.cache_points.__module__.startswith("cache_points_rs")
        assert cache_points.mark_cache_points.__module__.startswith("cache_points_rs")


def test_copied_runtime(tmp_path):
    path=tmp_path/"cache_points.py"
    shutil.copy2(cache_points.__file__,path)
    spec=importlib.util.spec_from_file_location("cache_points",path)
    module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)
    assert module.cache_points.__module__=="cache_points"
    assert module.cache_points([1],[])==[]
