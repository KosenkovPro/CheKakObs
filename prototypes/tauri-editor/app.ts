import {invoke} from '@tauri-apps/api/core'
import {EditorView,basicSetup} from 'codemirror'
import {markdown} from '@codemirror/lang-markdown'
import {oneDark} from '@codemirror/theme-one-dark'
import {Decoration,MatchDecorator,ViewPlugin} from '@codemirror/view'
const el=(s:string)=>document.querySelector<HTMLElement>(s)!
const query=el('#query') as HTMLInputElement
function msg(s:unknown){el('footer').textContent=String(s)}
window.onunhandledrejection=e=>msg(e.reason)
function button(parent:HTMLElement,label:string,fn:()=>void,on=false){
 const b=document.createElement('button');b.textContent=label;b.onclick=fn;if(on)b.className='on';parent.append(b)
}
type Note={path:string,text:string,rev:string,links:string[]}
type Tab=Note & {view:EditorView,dirty:boolean,busy:boolean}
let current:Tab|undefined, reading=false, offset=0, seq=0
const tabs=new Map<string,Tab>()
async function list(){
 const id=++seq,paths=await invoke<string[]>('list',{q:query.value,offset})
 if(id!==seq)return
 const tree=el('#tree');tree.replaceChildren()
 if(offset)button(tree,'← Назад',()=>{offset-=200;list()})
 let prev=''
 for(const p of paths){
 const dir=p.slice(0,p.lastIndexOf('/')+1)
 if(dir!==prev){const s=document.createElement('small');s.textContent=dir||'/';tree.append(s);prev=dir}
 button(tree,(dir?'　':'')+p.slice(dir.length,-3),()=>openNote(p),p===current?.path)
 }
 if(paths.length===200)button(tree,'Далее →',()=>{offset+=200;list()})
}
function side(t:Tab){
 const node=el('#links');node.replaceChildren()
 for(const link of new Set(t.links))button(node,link,()=>openNote(t.path,link))
}
function show(t:Tab){
 current=t;el('#edit').replaceChildren(t.view.dom)
 el('#edit').hidden=reading;el('#preview').hidden=!reading
 el('#mode').textContent=reading?'Править':'Читать'
 el('nav').replaceChildren()
 for(const tab of tabs.values())button(el('nav'),tab.path,()=>show(tab),tab===t)
 side(t)
 if(reading){
 const area=el('#preview');area.replaceChildren()
 for(const line of t.view.state.doc.toString().split('\n')){
 const m=line.match(/^(#{1,6}) /)
 const item=document.createElement(m?'h'+m[1].length:'div')
 item.textContent=line.slice(m?.[0].length||0).replace(/^- \[ \]/,'☐').replace(/^- \[x\]/i,'☑').replace(/^- /,'• ').replace(/\*\*/g,'').replace(/\[\[([^\]]+)\]\]/g,(_,s)=>s.split('|').pop())||' '
 area.append(item)
 }
 }else t.view.focus()
 msg(t.path+(t.dirty?' · изменено':''))
}
const wiki=new MatchDecorator({regexp:/\[\[[^\]\n]+\]\]/g,decoration:Decoration.mark({class:'cm-header'})})
async function openNote(path:string,link?:string){
 const n=await invoke<Note>('read',{path,link})
 const old=tabs.get(n.path);if(old)return show(old)
 const t={...n,dirty:false,busy:false} as Tab
 t.view=new EditorView({doc:n.text,extensions:[basicSetup,markdown(),oneDark,EditorView.lineWrapping,
 ViewPlugin.define(v=>({marks:wiki.createDeco(v),update(u){this.marks=wiki.updateDeco(u,this.marks)}}),{decorations:v=>v.marks}),
 EditorView.updateListener.of(u=>{if(u.docChanged){t.dirty=true;msg(t.path+' · изменено')}})]})
 tabs.set(t.path,t);show(t)
}
async function sync(t:Tab){
 if(t.busy||t.view.composing)return
 t.busy=true
 try{
 const {path,rev}=t
 if(t.dirty){
 const doc=t.view.state.doc,text=doc.toString()
 const [revision,links]=await invoke<[string,string[]]>('save',{path,rev,text})
 t.rev=revision;t.links=links;t.dirty=t.view.state.doc!==doc
 if(current===t){side(t);msg(path+(t.dirty?' · изменено':' · сохранено'))}
 }else if(current===t&&await invoke('changed',{path,rev})){
 const n=await invoke<Note>('read',{path})
 if(!t.dirty&&!t.view.composing){
 t.view.dispatch({changes:{from:0,to:t.view.state.doc.length,insert:n.text}})
 Object.assign(t,n,{dirty:false});if(current===t){show(t);msg(path+' · обновлено извне')}
 }
 }
 }finally{t.busy=false}
}
setInterval(()=>tabs.forEach(t=>sync(t)),900)
el('#save').onclick=()=>current&&sync(current)
el('#mode').onclick=()=>{if(current){reading=!reading;show(current)}}
el('#folder').onclick=async()=>{
 if([...tabs.values()].some(t=>t.busy||t.dirty))return msg('Сначала сохраните изменения')
 if(await invoke('folder'))location.reload()
}
let timer=0
query.oninput=()=>{clearTimeout(timer);offset=0;timer=window.setTimeout(list,300)}
window.addEventListener('keydown',e=>{
 if(!e.ctrlKey)return
 if(e.code==='KeyS')el('#save').click()
 else if(e.code==='KeyE')el('#mode').click()
 else if(e.code==='KeyO'||e.shiftKey&&e.code==='KeyF')query.focus()
 else return
 e.preventDefault()
},true)
window.onbeforeunload=e=>{if([...tabs.values()].some(t=>t.dirty))e.preventDefault()}
list().then(async()=>{const p=await invoke<string[]>('list',{q:'',offset:0});if(p.length)await openNote(p[0]);const frame=()=>new Promise<void>(resolve=>requestAnimationFrame(()=>resolve()))
 await frame()
 if(await invoke<boolean>('ready')&&p.length>=32){
 for(const path of p.slice(1,32))await openNote(path)
 await frame()
 const samples=[]
 for(let i=0;i<100;i++){
 const start=performance.now()
 show(tabs.get(p[i%2])!)
 await frame()
 samples.push(Math.round((performance.now()-start)*1000))
 }
 await invoke('record',{samples})
 }})
