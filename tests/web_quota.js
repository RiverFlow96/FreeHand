"use strict";
// Exercise actual sidebar code without invoking a browser or any provider.
const assert=require("node:assert/strict");
const fs=require("node:fs");
const vm=require("node:vm");
const app=fs.readFileSync(process.argv[2]||"src/freehand/web/app.js","utf8");
const source=app.slice(app.indexOf("const serviceLimits ="),app.indexOf("function drawModel()"));
function element(cls="",text=""){
  return {cls,text,children:[],attrs:{},hidden:false,classes:new Set(),
    get textContent(){return this.text+this.children.map(x=>x.textContent).join("")},
    classList:{toggle(){}},style:{setProperty(k,v){this[k]=v}},
    append(...x){this.children.push(...x)},prepend(...x){this.children.unshift(...x)},replaceChildren(...x){this.children=x},
    setAttribute(k,v){this.attrs[k]=v}};
}
const nodes={"service":element(),"service-wrap":element(),"service-card":element()};
nodes.service.classList.toggle=(k,v)=>v?nodes.service.classes.add(k):nodes.service.classes.delete(k);
const pending=[];
const ctx=vm.createContext({$:(id)=>nodes[id],el:(_tag,cls,text)=>element(cls,text||""),Date,URLSearchParams,splitSession:null,
  view:{session:"session-a",state:{chatgpt_account:"alice"}},api:path=>new Promise((resolve,reject)=>pending.push({path,resolve,reject}))});
vm.runInContext(source,ctx);
const run=code=>vm.runInContext(code,ctx);
const data=(service,fixture=false,stale=false)=>({items:[{service,state:"ok",source:"Codex CLI",plan:"plus",fixture,stale,account_match:"email",checked:Date.now()/1000,windows:[
 {id:"secondary",minutes:10080,used_percent:41,resets_at:Date.now()/1000+90000},
 {id:"primary",minutes:300,used_percent:4,resets_at:Date.now()/1000+8000}]}]});
(async()=>{
  const first=run("drawService('ChatGPT plan')");
  assert.match(pending[0].path,/account=alice&session=session-a/);
  pending[0].resolve(data("ChatGPT plan"));await first;
  assert.equal(nodes.service.textContent,"5h96%7d59%");assert.ok(!nodes.service.textContent.includes("TEST"));
  assert.ok(nodes["service-card"].textContent.includes("Codex CLI"));
  const mocked=run("drawService('ChatGPT quota (synthetic fixture)',false,'alice')");
  pending[1].resolve(data("ChatGPT quota (synthetic fixture)",true,true));await mocked;
  assert.equal(nodes.service.textContent,"TEST5h96%7d59%");
  assert.ok(nodes.service.classes.has("stale"));
  assert.ok(nodes["service-card"].textContent.includes("not real account limits"));
  const old=run("drawService('ChatGPT plan',false,'alice')");
  const next=run("drawService('ChatGPT plan',false,'bob')");
  pending[3].resolve({items:[{service:"ChatGPT plan",state:"account_mismatch",detail:"different account"}]});await next;
  pending[2].resolve(data("ChatGPT plan"));await old;
  assert.equal(nodes.service.textContent,"ChatGPT plan");
  assert.ok(nodes["service-card"].textContent.includes("different account"));
  const good=run("drawService('ChatGPT quota (synthetic fixture)',false,'bob')");
  pending[4].resolve(data("ChatGPT quota (synthetic fixture)",true,false));await good;
  assert.match(nodes.service.textContent,/TEST/);
  run("serviceLimits.at=0");
  const invalidated=run("drawService('ChatGPT quota (synthetic fixture)',true,'bob')");
  pending[5].reject(Object.assign(new Error("account changed"),{httpStatus:409}));await invalidated;
  assert.equal(nodes.service.textContent,"ChatGPT quota (synthetic fixture)");
  run("view.session='session-old'");
  const prior=run("drawService('ChatGPT plan',false,'bob')");
  assert.match(pending[6].path,/session=session-old/);
  assert.ok(nodes["service-card"].textContent.includes("Checking account quota"));
  run("view.session='session-new'");
  const current=run("drawService('ChatGPT plan',false,'bob')");
  assert.match(pending[7].path,/session=session-new/);
  pending[7].resolve({items:[{service:"ChatGPT plan",state:"error",detail:"Codex quota request timed out. Retry."}]});
  await current;
  pending[6].resolve(data("ChatGPT plan"));await prior;
  assert.equal(nodes.service.textContent,"ChatGPT plan");
  assert.ok(nodes["service-card"].textContent.includes("Codex quota request timed out"));
  assert.ok(!nodes["service-card"].textContent.includes("Checking account quota"));
  run("splitSession='pane-b'");
  const before=pending.length;await run("drawService('ChatGPT plan',true,'alice')");
  assert.equal(pending.length,before);
  console.log("8 quota sidebar scenarios passed");
})().catch(e=>{console.error(e);process.exit(1)});
