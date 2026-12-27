// SPDX-License-Identifier: AGPL-3.0-only
// Unit-check the packaged gallery's frame selection, controls and time loop
// with stub drawing calls. This is not a visual browser test.
const fs=require("node:fs"),vm=require("node:vm"),assert=require("node:assert/strict");
const source=fs.readFileSync(process.argv[2],"utf-8").split("<script>")[1].split("</script>")[0];
let seen=0,last=0;
class Fake {
 constructor(){this.children=[]; this.clientHeight=600;this.offsetTop=0}
 setAttribute(k,v){this[k]=v}
 append(el){this.children.push(el)}
 getContext(){return {fillRect(){},drawImage(img,x,y,w,h){
  assert.ok(img.complete&&img.naturalWidth===2304);
  assert.ok(x>=0&&y>=0&&x+w<=2304&&y+h<=1152);
  last=y/288*8+x/288;
  seen++;
 }}}
 scrollIntoView(){}
}
const els={},document={createElement:()=>new Fake(),getElementById:id=>els[id]??=new Fake(),addEventListener(){}};
els.skins=new Fake();els.skins.children=[new Fake(),new Fake(),new Fake()];
class Image {
 set src(v){assert.ok(v.startsWith("data:image/webp;base64,UklGR"));this.complete=true;this.naturalWidth=2304}
}
const context={Image,document,assert,matchMedia:()=>({matches:false}),requestAnimationFrame(){},read:()=>last};
vm.runInNewContext(source+String.raw`
assert.equal(actions.length,24);assert.equal(guide.length,11);assert.equal(total,714);
assert.equal(controls.length,24);assert.equal(tabs.length,3);assert.equal(sheets.length,3);
assert.equal(actions[16][1],"Drag");
const listed=guide.flatMap(row=>row[3].split(" / ").map(Number));
assert.deepEqual([...new Set(listed)].sort((x,y)=>x-y),actions.map((_,i)=>i+1));
for(const pages of sheets)assert.equal(pages.length,Math.ceil(total/32));
for(let k=0;k<3;k++){
 tabs[k].onclick();
 assert.equal(k,skin);
 for(let j=0;j<24;j++){
  controls[j].onclick();
  assert.equal(a,j);
  for(let i=0;i<clips[a][0];i++){
   seek(i);assert.equal(read(),(starts[j]+i)%32);assert.equal(frame,i)
  }
  $("next").onclick();assert.equal(frame,0);
  $("prev").onclick();assert.equal(frame,clips[j][0]-1);
  $("play").onclick();assert.equal(active,true);
  tick(100);tick(174);
  assert.ok(frame>=0&&frame<clips[j][0]&&cache.size<=5)
 }
}
for(const tr of $("map").children)for(const b of tr.children[0].children){
 b.onclick();assert.equal(a,Number(b.textContent)-1)
}
`,context);
console.log("Validated the 72 clips, frame indexing, controls and 11 trigger groups.",seen,"draws");
