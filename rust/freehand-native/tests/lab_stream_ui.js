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
const view={nativePreview:null,replaying:false,tool:null,editing:null,clock:0,asks:new Map()};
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
const retryStart=source.indexOf("function clearRetry()");
const retryEnd=source.indexOf("// The retried request",retryStart);
assert(retryStart>=0&&retryEnd>retryStart);
const handlers=eval("(()=>{"+source.slice(start,end)+source.slice(retryStart,retryEnd)
  +source.slice(showStart,showEnd)+";return {showEvent,clearNativePreview};})()");
const show=handlers.showEvent;
show({type:"native_preview",delta:"Hola 🦀"});
show({type:"native_preview",delta:" <script>inert</script>"});
assert.equal(body.length,1);
assert.equal(body[0].firstChild.data,"Hola 🦀 <script>inert</script>");
view.retry={attempt:1};
show({type:"hello",native_preview_reset:true,state:{}});
assert.equal(body.length,0);
assert.equal(view.retry,null);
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

// Actual Workbench historical tool card renderer: imported statuses and text
// must use the same inert text nodes as a normal completed tool.
class CardNode {
  constructor(tag, cls="", value="") {
    this.tag=tag;this.className=cls;this.textContent=value;this.children=[];
    this.dataset={};this.flags=new Set();
    this.classList={contains:k=>this.flags.has(k),add:k=>this.flags.add(k),
      remove:k=>this.flags.delete(k),toggle:(k,on)=>on?this.flags.add(k):this.flags.delete(k)};
  }
  append(...children){this.children.push(...children);}
  setAttribute(k,v){this[k]=v;}
  set innerHTML(_){throw new Error("imported tool card must not use HTML insertion");}
}
const cardStart=source.indexOf("function toolDescription(args)");
const cardEnd=source.indexOf("// A turn that is over",cardStart);
assert(cardStart>=0 && cardEnd>cardStart);
const cards=eval("(()=>{const el=(tag,cls,text)=>new CardNode(tag,cls,text);"
  +"const icon=()=>new CardNode('icon');const step=()=>{const n=new CardNode('details');"
  +"n.parentNode=new CardNode('details');n.flags.add('running');return n;};"
  +source.slice(cardStart,cardEnd)+";return {addTool,endTool};})()");
const bash=cards.addTool("bash",{description:"Imported historical Bash (arguments omitted)"});
cards.endTool(bash,{done:true,ok:false,status:"Historical · exit 7 · 0.1s",
  output:"Original command and output withheld. No command was run during adoption."});
assert.equal(bash.command,"bash");
assert.equal(bash.status.textContent,"Historical · exit 7 · 0.1s");
assert.equal(bash.output.textContent,"Original command and output withheld. No command was run during adoption.");
assert.equal(bash.box.children[0].children[0].textContent,"Imported historical Bash (arguments omitted)");
assert(!bash.box.classList.contains("running") && bash.box.classList.contains("failed"));
const question=cards.addTool("request_user_input",{questions:[{title:"Imported historical question"}]});
cards.endTool(question,{done:true,ok:true,status:"Historical · answered",output:"Original question and answer withheld."});
assert.equal(question.box.children[0].children[0].textContent,"Asked 1 question");
assert.equal(question.box.children[1].className,"asked-list");
assert.equal(question.box.children[1].children[0].textContent,"Imported historical question");
assert.equal(question.output.textContent,"Original question and answer withheld.");
assert.equal(question.status.textContent,"Historical · answered");
assert(!question.box.classList.contains("running")&&!question.box.classList.contains("failed"));
console.log("Native Workbench imported tool cards: historical status and inert redacted text verified");


// Actual user message renderer receives only newly numbered, session-scoped
// imported images. No original URLs or filesystem paths are passed to the DOM.
CardNode.prototype.addEventListener=function(){};
const pictureStart=source.indexOf("function userNode(");
const pictureEnd=source.indexOf("// Keep the session with the click:",pictureStart);
assert(pictureStart>=0&&pictureEnd>pictureStart);
const lateStart=source.indexOf("function lateReply(text)");
const lateEnd=source.indexOf("// A request that went on without waiting:",lateStart);
assert(lateStart>=0&&lateEnd>lateStart);
const pictureRenderer=eval("(()=>{const el=(tag,cls,text)=>new CardNode(tag,cls,text);"
  +"const icon=()=>new CardNode('icon');const view={session:'new-native-session',asks:new Map()};"
  +"const splitMessageFiles=text=>({text,files:[]});const authURL=url=>url+'?ticket=synthetic';"
  +"const viewPicture=()=>{};const IMAGE_ONLY_TEXT='(see the image)';"
  +source.slice(lateStart,lateEnd)+source.slice(pictureStart,pictureEnd)+";return userNode;})()");
const importedPicture=pictureRenderer({text:"See approved images",images:2,pictures:["0001.png","0002.png"],n:0});
assert(importedPicture.classList.contains("has-attachments"));
const showPics=importedPicture.children[0];
assert.equal(showPics.children.length,2);
assert.deepEqual(showPics.children.map(n=>n.src),[
  "/api/sessions/new-native-session/images/0001.png?ticket=synthetic",
  "/api/sessions/new-native-session/images/0002.png?ticket=synthetic"]);
assert(showPics.children.every(n=>n.tag==="img"&&n.loading==="lazy"));
assert.equal(importedPicture.children[1].textContent,"See approved images");
console.log("Native Workbench imported pictures: numbered private session asset rendering verified");
