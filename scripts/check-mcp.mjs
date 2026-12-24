// Optional interop check. Install the SDK under target/mcp-sdk (see docs/MCP.md).
import { createRequire } from "node:module";
import { mkdir, mkdtemp, writeFile, readFile, readdir, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";
const require = createRequire(new URL("../target/mcp-sdk/package.json", import.meta.url));
const {Client} = require("@modelcontextprotocol/sdk/client/index.js");
const {StdioClientTransport} = require("@modelcontextprotocol/sdk/client/stdio.js");
let directory="../target/release/";
if(process.argv[2]==="--local-install"){
  const id=process.argv[3];
  assert.match(id??"",/^[0-9a-f]{32}$/);
  directory=`../target/checks/clean-${id}/Приложение CheKakObs/`;
}
const command=fileURLToPath(new URL(directory+"chekakobs-mcp"+(process.platform==="win32"?".exe":""),import.meta.url));
const temp=await mkdtemp(join(tmpdir(),"CKObs-sdk-"));
const root=join(temp,"Вторая папка");
const client = new Client({name:"chekakobs-interop",version:"0.1.0"});
try {
  await mkdir(root);
  const path="День.md";
  const source="\uFEFF---\r\nid: 007\r\n---\r\n# План\r\n- [ ] Проверить #работа/тест";
  await writeFile(join(root,path),source);
  await client.connect(new StdioClientTransport({command,args:["--vault",root]}));
  const tools=await client.listTools();
  assert.deepEqual(tools.tools.map(t=>t.name).sort(),[
    "list_notes","note_backlinks","note_outline","note_properties","note_tasks",
    "propose_edit","read_note","search_notes","unresolved_links"
  ]);
  assert(tools.tools.every(t=>t.annotations.readOnlyHint));
  async function call(name,args){
    const value=await client.callTool({name,arguments:args});
    assert.equal(value.isError,false,JSON.stringify(value));
    assert.deepEqual(JSON.parse(value.content[0].text),value.structuredContent);
    return value.structuredContent;
  }
  assert.deepEqual((await call("list_notes",{})).paths,[path]);
  const first=await call("read_note",{path,limit:8});
  const rest=await call("read_note",{path,offset:first.nextOffset,revision:first.revision});
  assert.equal(first.text+rest.text,source.slice(1).replaceAll("\r\n","\n"));
  assert.equal((await call("note_tasks",{path,done:false})).tasks[0].line,5);
  assert.equal((await call("note_properties",{path})).properties[0].name,"id");
  assert.deepEqual((await call("note_backlinks",{path})).backlinks,[]);
  assert.deepEqual((await call("unresolved_links",{})).links,[]);
  assert.equal((await call("note_outline",{path})).headings[0].line,4);
  assert.equal((await call("search_notes",{query:"tag:#работа"})).groups[0].lines[0].line,5);
  assert.equal(await readFile(join(root,path),"utf8"),source);
  assert.deepEqual(await readdir(root),[path]);
  console.log("MCP SDK stdio OK",client.getServerVersion());
} finally {
  await client.close();
  await rm(temp,{recursive:true,force:true});
}
