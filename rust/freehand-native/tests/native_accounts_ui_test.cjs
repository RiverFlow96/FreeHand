// Exercise the renderer's real event handlers and polling in a minimal DOM.
// No Chromium launch, provider login, or actual account is needed.
"use strict";
const assert = require("node:assert/strict");
const fs = require("node:fs");
const vm = require("node:vm");
const path = require("node:path");

class Element {
  constructor(tag = "div") {
    this.tagName = tag.toUpperCase();
    this.children = [];
    this.dataset = {};
    this.listeners = {};
    this.attributes = {};
    this.hidden = false;
    this.disabled = false;
    this._text = "";
    this.value = "";
  }
  set textContent(v) { this._text = String(v); this.children = []; }
  get textContent() { return this._text + this.children.map(n => n.textContent).join(""); }
  append(...items) { for (const n of items) { n.parentElement = this; this.children.push(n); } }
  replaceChildren(...items) { this.children = []; this._text = ""; this.append(...items); }
  setAttribute(k, v) { this.attributes[k] = String(v); }
  addEventListener(name, fn) { (this.listeners[name] ||= []).push(fn); }
  fire(name) { if (name === "click" && this.disabled) return; for (const fn of this.listeners[name] || []) fn(); }
  querySelectorAll(tag) {
    return this.children.flatMap(n => (n.tagName === tag.toUpperCase() ? [n] : []).concat(n.querySelectorAll(tag)));
  }
  focus() { this.focused = true; }
  select() { this.selected = true; }
  set selectedIndex(i) { this.value = this.children[i]?.value || ""; }
  showModal() { this.open = true; }
  close() { this.open = false; }
}

const ids = ["add-account", "refresh", "account-list", "account-status", "cancel-login", "mode",
  "logout-dialog", "logout-account", "logout-back", "logout-confirm","connected-launch","next-profile",
  "next-state","prepare-launch","next-result","launch-command","profile-route","pinned-connection","select-command"];
const nodes = Object.fromEntries(ids.map(id => [id, new Element(id.includes("account") ? "div" : "button")]));
nodes["account-status"].parentElement = new Element("section");
nodes["connected-launch"].hidden=true;
const state = {mode:"synthetic",active:"a",accounts:[
  {id:"a",email:"safe@example.invalid",ready:true,registered:true,signed_in:true},
  {id:"b",email:"<img src=x onerror=bad()>",ready:true,registered:true,signed_in:true}],
operation:{id:0,status:"idle",busy:false,cancellable:false}};
const requests = [];
const storage = new Map();
let timer, replaced = "", next = 0, reads = 0;
const ctx = {
  document:{getElementById:id=>nodes[id],createElement:tag=>new Element(tag)},
  location:{search:"?token=LOCAL-TEST",pathname:"/"},
  URLSearchParams,
  sessionStorage:{getItem:k=>storage.get(k),setItem:(k,v)=>storage.set(k,v)},
  history:{replaceState:(_a,_b,url)=>{replaced=url;}},
  setTimeout:fn=>{timer=fn;return 1;},
  clearTimeout:()=>{timer=null;},
  fetch:async(url,options)=>{
    assert.equal(options.headers.Authorization,"Bearer LOCAL-TEST");
    assert.equal(options.credentials,"omit");
    assert(!url.includes("LOCAL-TEST"));
    if (options.method==="GET") reads++;
    if (options.method==="POST") {
      let body=JSON.parse(options.body);
      requests.push(body);
      if (url === "/api/accounts/prepare") return {ok:true,json:async()=>({command:"'freehand' '--connected-text' '/private/new'"})};
      if (body.action==="login") state.operation={id:++next,action:"login",status:"awaiting_browser",busy:true,cancellable:true};
      if (body.action==="cancel") state.operation={id:body.id,action:"login",status:"cancelled",busy:false,cancellable:false,outcome:{message:"Cancelled"}};
      if (body.action==="select") {
        state.active=body.subject; state.operation={id:++next,action:"select",status:"done",busy:false,cancellable:false};
      }
      if (body.action==="logout") {
        let user=state.accounts.find(a=>a.id===body.subject);user.ready=false;user.signed_in=false;
        state.operation={id:++next,action:"logout",status:"done",busy:false,cancellable:false,outcome:{revoked:false}};
      }
    }
    return {ok:true,json:async()=>JSON.parse(JSON.stringify(state))};
  }
};
const source=fs.readFileSync(path.resolve(__dirname,"../../../src/freehand/web/native-accounts.js"),"utf8");
// From rust/freehand-native/tests up three levels to project root.
vm.runInNewContext(source,ctx);
const flush=()=>new Promise(resolve=>setImmediate(resolve));
(async()=>{
  await flush();
  assert.equal(replaced,"/");
  assert.equal(storage.get("freehandAccountManagerTicket"),"LOCAL-TEST");
  assert(nodes["account-list"].textContent.includes("<img src=x onerror=bad()>"));
  assert.equal(nodes["account-list"].querySelectorAll("img").length,0);
  assert.equal(nodes["mode"].hidden,false);
  nodes["add-account"].fire("click");
  await flush();
  assert.deepEqual(requests[0],{action:"login"});
  assert(nodes["add-account"].disabled);
  assert(!nodes["cancel-login"].hidden);
  assert.equal(typeof timer,"function");
  const beforePoll=reads;
  timer();
  await flush();
  assert.equal(reads,beforePoll+1);
  nodes["cancel-login"].fire("click");
  await flush();
  assert.deepEqual(requests[1],{action:"cancel",id:1});
  assert(!nodes["add-account"].disabled);
  const use=nodes["account-list"].querySelectorAll("button").find(x=>x.textContent==="Use account");
  use.fire("click");
  await flush();
  assert.deepEqual(requests[2],{action:"select",subject:"b"});
  const signout=nodes["account-list"].querySelectorAll("button").filter(x=>x.textContent==="Sign out")[1];
  signout.fire("click");
  assert(nodes["logout-dialog"].open);
  assert.equal(requests.length,3);
  nodes["logout-back"].fire("click");
  assert(!nodes["logout-dialog"].open);
  assert.equal(requests.length,3);
  signout.fire("click");
  nodes["logout-confirm"].fire("click");
  await flush();
  assert.deepEqual(requests[3],{action:"logout",subject:"b",confirm:true});
  assert(nodes["account-status"].textContent.includes("not confirmed"));
  state.connected={current:{connection_id:"a-profile",model:"model-a",route:{account:"a"}},
    profiles:[{id:"a-profile",name:"A",ready:true,route:{connection_id:"a-profile",model:"model-a",route:{account:"a"}}},
      {id:"b-profile",name:"B",ready:true,route:{connection_id:"b-profile",model:"model-b",route:{account:"b"}}}]};
  nodes["refresh"].fire("click");await flush();
  assert(!nodes["connected-launch"].hidden);
  assert(nodes["pinned-connection"].textContent.includes("Account: a"));
  nodes["next-profile"].value="b-profile";nodes["next-profile"].fire("change");
  nodes["next-state"].value="/private/new";nodes["next-state"].fire("input");
  assert(nodes["profile-route"].textContent.includes("Account: b"));
  assert(!nodes["prepare-launch"].disabled);
  nodes["prepare-launch"].fire("click");await flush();
  assert.deepEqual(requests[4],{profile:"b-profile",state:"/private/new"});
  assert(!nodes["next-result"].hidden);assert(nodes["launch-command"].value.includes("--connected-text"));
  nodes["select-command"].fire("click");assert(nodes["launch-command"].selected);
  nodes["next-state"].value="/private/other";nodes["next-state"].fire("input");assert(nodes["next-result"].hidden);
  console.log("native account manager renderer: safe text, login, poll, cancel, selection and confirmed logout");
})().catch(err=>{ console.error(err);process.exitCode=1; });
