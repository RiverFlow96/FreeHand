// Exercise the actual shipped app.js preview handler using minimal inert DOM
// stubs. Browser/Electron and WebKit integration are separately compiled.
const fs=require("node:fs");
const path=require("node:path");
const assert=require("node:assert/strict");
const source=fs.readFileSync(path.resolve(__dirname,"../../../src/freehand/web/app.js"),"utf8");
const body=[];
class Node {
  constructor(tag,cls="",text=""){this.tag=tag;this.className=cls;this.textContent=text;this.children=[];this.isConnected=true;}
  get firstChild(){return this.children[0];}
  append(n){this.children.push(n);}
  remove(){this.isConnected=false;let i=body.indexOf(this);if(i>=0)body.splice(i,1);}
}
const document={createTextNode(data){return {data,appendData(delta){this.data+=delta;}};}};
const view={nativePreview:null,replaying:false,tool:null,editing:null,clock:0};
const el=(tag,cls,text)=>new Node(tag,cls,text);
const add=node=>{body.push(node);return node;};
const nearBottom=()=>true,toBottom=()=>{},syncLatest=()=>{},endGroup=()=>{},working=()=>{},closeBlocks=()=>{};
const sayNode=(text,cls)=>new Node("div",cls,text);
const setState=()=>{},drawRetry=()=>{},atWork=()=>false,loadOverview=async()=>{},refreshChanged=()=>{};
const start=source.indexOf("function clearNativePreview()");
const end=source.indexOf("function closeBlocks(",start);
const showStart=source.indexOf("function showEvent(ev)");
const showEnd=source.indexOf("// A turn ended in session",showStart);
assert(start>=0&&end>start&&showStart>=0&&showEnd>showStart);
const handlers=eval("(()=>{"+source.slice(start,end)+source.slice(showStart,showEnd)+";return {showEvent,clearNativePreview};})()");
const show=handlers.showEvent;
show({type:"native_preview",delta:"Hola 🦀"});
show({type:"native_preview",delta:" <script>inert</script>"});
assert.equal(body.length,1);
assert.equal(body[0].firstChild.data,"Hola 🦀 <script>inert</script>");
show({type:"hello",native_preview_reset:true,state:{}});
assert.equal(body.length,0);
show({type:"native_preview",text:"Hola 🦀 <script>inert</script>"});
show({type:"native_preview",delta:"!"});
assert.equal(body[0].firstChild.data,"Hola 🦀 <script>inert</script>!");
show({type:"assistant",text:"committed final"});
assert.equal(body.length,1);
assert.equal(body[0].textContent,"committed final");
show({type:"native_preview",delta:"cancelled partial"});
show({type:"native_preview",clear:true});
assert.equal(body.length,1);
view.tool={live:"old",output:{scrollHeight:0,clientHeight:0,scrollTop:0,textContent:"old"}};
show({type:"hello",native_preview_reset:true,state:{}});
assert.equal(view.tool.live,"");
show({type:"native_tool_preview",text:"stdout"});
show({type:"native_tool_preview",delta:"stderr"});
assert.equal(view.tool.output.textContent,"stdoutstderr");
show({type:"native_tool_preview",text:"reconnect"});
assert.equal(view.tool.output.textContent,"reconnect");
console.log("Native Workbench live preview: inert text, reconnect replacement, final de-duplication and tool output verified");
