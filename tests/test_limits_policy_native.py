"""Quota numeric policy parity against the prior standalone Python loop."""
import math
import random
from freehand import limits_policy

def original(snapshot):
    out=[]
    for key in ("primary","secondary"):
        w=snapshot.get(key)
        if not isinstance(w,dict):continue
        used=w.get("usedPercent")
        if isinstance(used,bool) or not isinstance(used,(float,int)) or not math.isfinite(used):continue
        resets,minutes=w.get("resetsAt"),w.get("windowDurationMins")
        positive=lambda v:isinstance(v,(float,int)) and not isinstance(v,bool) and math.isfinite(v) and v>0
        out.append({"id":key,"used_percent":max(0.0,min(100.0,float(used))),"minutes":int(minutes) if positive(minutes) else None,"resets_at":float(resets) if positive(resets) else None})
    return out

def test_window_parity_against_pre_port():
    rng=random.Random(42633)
    vals=[None,True,False,0,-1,300,10080,1e9,float("nan"),float("inf"),float("-inf"),"4",{},[],1.5,99,110,2**63,1e20]
    for _ in range(700):
        s={key:{f:rng.choice(vals) if rng.random()<.5 else rng.uniform(-10000,10000) for f in ("usedPercent","resetsAt","windowDurationMins")} for key in ("primary","secondary")}
        assert limits_policy.windows(s)==original(s)

def test_account_identity_never_exposes_emails():
    assert limits_policy.account_match("a@example.invalid","b@example.invalid",True)=="different"
    assert limits_policy.account_match("a@example.invalid","",True)=="unverified"
    assert limits_policy.account_match("","",False)=="unknown"
    assert limits_policy.account_match("a@example.invalid","a@example.invalid",True)=="email"
