// Run the shipped native settings pane against small DOM stubs. No browser,
// network, account keys or real provider. Backend HTTP tests run separately.
const fs = require("node:fs");
const assert = require("node:assert/strict");
const path = require("node:path");
const source = fs.readFileSync(path.resolve(__dirname,"../../../src/freehand/web/workbench.js"),"utf8");
const start=source.indexOf("    async nativeModels(body, sid)");
const end=source.indexOf("    async models(body, sid",start);
assert(start>=0 && end>start);
class Node {
  constructor(tag,content="",children=[]){this.tag=tag;this.textContent=content;this.children=children;this.attrs={};this.value="";this.open=false;}
  append(...children){this.children.push(...children);}
  replaceChildren(...children){this.children=children;}
  setAttribute(k,v){this.attrs[k]=v;}
  querySelector(){return null;}
}
const el=(tag,cls,content)=>new Node(tag,content||"");
const text=(words)=>new Node("p",words);
const card=(title,detail,...children)=>new Node("card",title,children);
const heading=(title)=>new Node("heading",title);
const actions=(note,...children)=>new Node("actions",note,children);
const disclosure=(title,...children)=>new Node("details",title,children);
const textBox=(value,type="text")=>{let n=new Node("input");n.value=value;n.type=type;return n;};
const select=(options,value,change)=>{const n=new Node("select");n.value=value;n.options=options;n.change=change;return n;};
const field=(name,value,type)=>{const input=textBox(value,type);return {input,wrap:new Node("field",name,[input])};};
const button=(title,run)=>{const n=new Node("button",title);n.run=run;return n;};
const data={native_offline:true,active:"current",test_accounts:[{id:"test-a",label:"Account A"}],items:[{id:"current",name:"Profile A",test_account:"test-a",config:{provider:"openai-responses",model:"gpt-6-astra",reasoning_effort:"high"},models:["gpt-6-astra"]}]};
const calls=[];
const request=async(name)=>{assert.equal(name,"connections");return structuredClone(data);};
const post=async(name,payload,sid)=>{calls.push({name,payload,sid});return {ok:true};};
const active=()=>true,loadOverview=async()=>{},drawModel=()=>{},danger=async()=>true;
const view={session:"sid",models:null};
const panels=eval("({"+source.slice(start,end).replace(/,\s*$/,"")+"})");
const all=(node)=>[node,...node.children.filter(c=>c instanceof Node).flatMap(all)];
(async()=>{
  const body=new Node("body");
  await panels.nativeModels(body,"sid");
  assert(all(body).some(n=>n.textContent.includes("No real account")));
  assert(!all(body).some(n=>n.type==="password"));
  const newAccount=all(body).find(n=>n.attrs["aria-label"]==="New synthetic account label");
  newAccount.value="Account B";
  await all(body).find(n=>n.textContent==="Add test account").run();
  assert.deepEqual(calls.at(-1),{name:"test-accounts",payload:{operation:"save",label:"Account B"},sid:"sid"});
  const fields=all(body);
  fields.filter(n=>n.attrs["aria-label"]==="Test connection name").at(-1).value="Profile B";
  fields.filter(n=>n.attrs["aria-label"]==="Preview model").at(-1).value="gpt-5-pro";
  fields.filter(n=>n.attrs["aria-label"]==="Synthetic account").at(-1).value="test-a";
  await fields.find(n=>n.textContent==="Add test connection").run();
  const saved=calls.at(-1);
  assert.equal(saved.name,"connection");assert.equal(saved.payload.name,"Profile B");
  assert.equal(saved.payload.config.model,"gpt-5-pro");assert.equal(saved.payload.test_account,"test-a");
  assert(!("key" in saved.payload));
  console.log("native settings UI: synthetic account and selected profile submissions verified");
})().catch(e=>{console.error(e);process.exit(1);});
