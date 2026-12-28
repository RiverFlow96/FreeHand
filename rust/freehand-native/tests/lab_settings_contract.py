"""Native Workbench settings/catalog/connection metadata without credentials or inference."""
from pathlib import Path
import http.client
import json
import unittest
from urllib.parse import urlencode
from freehand import modelmetadata, session_config
import lab_projects_contract

class SettingsContract(unittest.TestCase):
    setUp=lab_projects_contract.ProjectsContract.setUp
    tearDown=lab_projects_contract.ProjectsContract.tearDown
    start=lab_projects_contract.ProjectsContract.start
    stop=lab_projects_contract.ProjectsContract.stop
    query=lab_projects_contract.ProjectsContract.query
    call=lab_projects_contract.ProjectsContract.call
    opening=lab_projects_contract.ProjectsContract.opening
    create=lab_projects_contract.ProjectsContract.create
    send=lab_projects_contract.ProjectsContract.send

    def save(self,name,provider="openai-responses",model="gpt-6-astra",effort="high",**extra):
        return self.call("/api/workbench/connection",{"name":name,"config":{"provider":provider,"model":model,"reasoning_effort":effort},**extra})["id"]
    def config(self,sid,key,value,**extra):
        return self.call(f"/api/sessions/{sid}/config",{"key":key,"value":value,**extra})["state"]

    def test_preferences_persist_and_snapshot_isolation(self):
        self.assertEqual(self.call("/api/settings")["values"]["web_theme"],None)
        a=self.create(self.a)
        for k,v in [("web_theme","light"),("show_thinking","titles"),("notify","off"),("progress_updates",False),("next_question",True)]:
            self.assertEqual(self.call("/api/settings",{"key":k,"value":v})["values"][k],v)
        overview=self.call("/api/state");self.assertEqual(overview["theme"],"light");self.assertEqual(overview["show_thinking"],"titles")
        b=self.create(self.a)
        self.assertTrue(self.opening(a)["state"]["progress_updates"])
        self.assertFalse(self.opening(b)["state"]["progress_updates"])
        self.assertTrue(self.opening(b)["state"]["next_question"])
        self.config(a,"progress_updates",False);self.config(a,"next_question",True)
        self.stop();self.start()
        self.assertEqual(self.call("/api/settings")["values"]["notify"],"off")
        self.assertEqual(self.opening(a)["seq"],2)
        self.assertTrue(self.opening(a)["state"]["next_question"])
        self.call("/api/settings",{"key":"web_theme","value":None})
        self.assertEqual(self.call("/api/state")["theme"],"dark")

    def test_catalog_and_model_list_match_original(self):
        p=self.call("/api/models")
        self.assertTrue(p["native_offline"]);self.assertIn("gpt-6-astra",p["models"])
        bundled=modelmetadata.bundled_efforts()
        for model in p["models"]:
            expected=modelmetadata.efforts([bundled],"https://api.openai.com/v1",model)
            self.assertEqual(p["efforts"][model],expected if expected is not None else list(modelmetadata.DEFAULT_EFFORTS))
        ids=[" gpt-5-pro ","gpt-5-pro","", "gpt-5.2","test-custom"]
        a=self.save("Second account (test)")
        self.call("/api/workbench/connection",{"operation":"models","id":a,"models":ids})
        got=self.query("/api/models",connection=a)
        expected=session_config.model_list(ids)["models"]
        self.assertEqual(got["models"],["gpt-6-astra",*expected])
        self.assertEqual(got["efforts"]["test-custom"],list(modelmetadata.DEFAULT_EFFORTS))
        self.assertEqual(got["efforts"]["gpt-5-pro"],["high"])
        anth=self.save("Claude (test)",provider="anthropic",model="claude-opus-5-5")
        got=self.query("/api/models",connection=anth)
        for m in got["models"]:
            expected=modelmetadata.efforts([bundled],"https://api.anthropic.com/v1",m)
            self.assertEqual(got["efforts"][m],expected if expected is not None else list(modelmetadata.DEFAULT_EFFORTS))
        self.assertEqual(self.call("/api/workbench/connection-models",{"id":anth})["models"],got["models"])

    def test_two_same_provider_profiles_frozen_session_and_remove(self):
        a=self.create(self.a)
        p=self.save("Account B (test)",model="gpt-5-pro",effort="low",default=True)
        b=self.create(self.b)
        self.assertEqual(self.opening(a)["state"]["connection"],"current")
        self.assertEqual(self.opening(b)["state"]["connection"],p)
        self.assertEqual(self.opening(b)["state"]["reasoning_effort"],"high") # original nearest supported
        self.assertEqual(self.query("/api/models",connection=p)["current"],"gpt-5-pro")
        self.save("Account B renamed",model="gpt-5.2",effort="medium",id=p)
        self.assertEqual(self.opening(b)["state"]["model"],"gpt-5-pro")
        self.assertEqual(self.call("/api/state")["model"],"gpt-5.2")
        self.call("/api/workbench/connection",{"operation":"delete","id":p,"confirm":True},expected=409)
        self.call("/api/workbench/connection",{"operation":"activate","id":"current"})
        self.call("/api/workbench/connection",{"operation":"delete","id":p},expected=400)
        self.call("/api/workbench/connection",{"operation":"delete","id":p,"confirm":True})
        self.stop();self.start()
        state=self.opening(b)["state"]
        self.assertEqual(state["connection"],p);self.assertEqual(state["model"],"gpt-5-pro")
        self.assertEqual(self.call(f"/api/sessions/{b}/models")["current"],"gpt-5-pro")
        self.assertEqual(len(self.call("/api/workbench/connections")["items"]),1)
        self.assertTrue(state["service"].startswith("TEST ·"))
        self.assertIsNone(state["chatgpt_account"])

    def test_session_config_events_model_switch_preserve_fixture_and_history(self):
        a=self.create(self.a)
        self.send(a,"hello")
        old=self.opening(a)
        b=self.save("Other (test)","anthropic","claude-opus-5-5","high")
        c=http.client.HTTPConnection("127.0.0.1",self.port,timeout=5)
        c.request("GET",f"/api/sessions/{a}/events?after=4&ticket={old['asset_ticket']}")
        stream=c.getresponse();self.assertEqual(stream.status,200)
        def ev():
            line=stream.readline().decode().strip();self.assertTrue(line.startswith("id: "))
            val=json.loads(stream.readline()[6:]);stream.readline();self.assertEqual(int(line[4:]),val["seq"]);return val
        self.assertEqual(ev()["type"],"hello")
        state=self.config(a,"model","gpt-5-pro")
        self.assertEqual(state["reasoning_effort"],"high");self.assertEqual(ev()["seq"],5)
        self.call(f"/api/sessions/{a}/config",{"key":"reasoning_effort","value":"low"},expected=400)
        state=self.config(a,"model","claude-opus-5-5",connection=b)
        self.assertEqual(state["connection"],b);self.assertEqual(ev()["seq"],6)
        self.config(a,"reasoning_effort","medium");self.assertEqual(ev()["state"]["reasoning_effort"],"medium")
        self.send(a,"still offline")
        events=[ev() for _ in range(4)];self.assertEqual([e["seq"] for e in events],[8,9,10,11])
        self.assertEqual(events[-1]["state"]["model"],"claude-opus-5-5")
        self.assertEqual(events[-1]["state"]["model_calls"],0)
        self.assertIn("Offline fixture response",events[1]["delta"])
        c.close()
        cfg=json.loads((self.root/"sessions"/a/"config.json").read_text())
        self.assertEqual(cfg["provider"],"offline-fixture");self.assertEqual(cfg["model"],"offline-fixture")
        self.stop();self.start()
        state=self.opening(a)["state"];self.assertEqual(state["reasoning_effort"],"medium")
        self.assertEqual(self.opening(a)["seq"],11)

    def test_test_account_registry_and_frozen_binding(self):
        acct=self.call("/api/workbench/test-accounts",{"label":"Second synthetic account"})["id"]
        p=self.save("Second connection",test_account=acct,default=True)
        sid=self.create(self.a)
        old=self.opening(sid)["state"]
        self.assertEqual(old["test_account"],acct);self.assertIn("Second synthetic account",old["account"])
        self.assertIsNone(old["chatgpt_account"])
        self.call("/api/workbench/test-accounts",{"operation":"save","id":acct,"label":"New synthetic label"})
        self.assertEqual(self.opening(sid)["state"]["account"],old["account"])
        new=self.create(self.a)
        self.assertIn("New synthetic label",self.opening(new)["state"]["account"])
        self.call("/api/workbench/test-accounts",{"operation":"delete","id":acct,"confirm":True},expected=409)
        self.save("Unbound profile",id=p,test_account=None)
        self.call("/api/workbench/test-accounts",{"operation":"delete","id":acct,"confirm":False},expected=400)
        self.call("/api/workbench/test-accounts",{"operation":"delete","id":acct,"confirm":True})
        self.stop();self.start()
        self.assertEqual(self.opening(sid)["state"]["test_account"],acct)
        data=self.call("/api/workbench/connections")
        self.assertNotIn(acct,[a["id"] for a in data["test_accounts"]]);self.assertEqual(data["chatgpt_accounts"],[])
        self.call("/api/workbench/test-accounts",{"label":"bad","token":"not allowed"},expected=400)

    def test_secrets_and_unapproved_values_refused(self):
        sid=self.create(self.a)
        secret="never-write-secret-123"
        for request in [
            {"name":"bad","config":{"provider":"openai-responses","model":"gpt-6-astra","api_base":"https://secret.invalid"}},
            {"name":"bad","config":{"provider":"anthropic","model":"claude-opus-5-5","auth":"chatgpt"}},
            {"name":"bad","key":secret,"config":{"provider":"openai-responses"}},
            {"name":"bad","config":{"provider":"native-fixture","model":"test"}},
            {"name":"bad","config":{"provider":"openai-responses","model":"bad\u0001model"}},
            {"name":"bad","config":{"provider":"openai-responses","reasoning_effort":"persistent"}},
        ]: self.call("/api/workbench/connection",request,expected=400)
        self.call("/api/settings",{"key":"notify","value":True},expected=400)
        self.call("/api/settings",{"key":"progress_updates","value":1},expected=400)
        self.call(f"/api/sessions/{sid}/config",{"key":"api_key","value":secret},expected=400)
        self.call("/api/login",{"service":"chatgpt"},expected=501)
        self.call("/api/workbench/connection",{"operation":"models","id":"current","models":[{"marker":"bad"}]},expected=400)
        self.call("/api/workbench/connections",auth=False,expected=403)
        self.call("/api/settings",{"key":"notify","value":"off"},auth=False,expected=403)
        self.assertEqual(self.opening(sid)["seq"],0)
        for f in self.root.rglob("*"):
            if f.is_file():self.assertNotIn(secret.encode(),f.read_bytes())

if __name__=="__main__":unittest.main(verbosity=2)
