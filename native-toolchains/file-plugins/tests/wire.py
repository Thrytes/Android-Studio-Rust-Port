"""Exercise the built server with byte-framed requests and bounded reads."""
import json
import os
import queue
import subprocess
import sys
import threading
import time
from pathlib import Path

EXE = sys.argv[1] if len(sys.argv)>1 else "target/debug/rstudio-files.exe"
URI = "file:///C:/Test%20folder/%25-%E9%9B%AA.json"

def position(line=0, character=0):
    return dict(line=line, character=character)

class Client:
    def read(self):
        stream=self.proc.stdout
        while header:=stream.readline():
            assert header.startswith(b"Content-Length: ")
            size=int(header.split(b":")[1])
            assert stream.readline()==b"\r\n"
            self.messages.put(json.loads(stream.read(size)))

    def __enter__(self):
        self.messages=queue.Queue()
        start=time.perf_counter()
        self.proc=subprocess.Popen([EXE],stdin=subprocess.PIPE,stdout=subprocess.PIPE,
            creationflags=subprocess.CREATE_NO_WINDOW if os.name=="nt" else 0)
        try:
            threading.Thread(target=self.read,daemon=True).start()
            result=self.ask("initialize")
            self.elapsed=(time.perf_counter()-start)*1000
            assert result["capabilities"]["textDocumentSync"]==2
            self.send("initialized")
            return self
        except BaseException:
            self.stop()
            raise

    def stop(self):
        if self.proc.poll() is None:
            self.proc.kill()
        self.proc.wait(timeout=5)

    def __exit__(self,exc,*args):
        try:
            if not exc:
                assert self.ask("shutdown") is None
                self.send("exit")
                assert self.proc.wait(timeout=5)==0
        finally:
            self.stop()

    def raw(self,body):
        self.proc.stdin.write(f"Content-Length: {len(body)}\r\n\r\n".encode()+body)
        self.proc.stdin.flush()

    def send(self,method,**args):
        self.raw(json.dumps(dict(jsonrpc="2.0",method=method,**args),ensure_ascii=False).encode())

    def receive(self):
        return self.messages.get(timeout=10)

    def ask(self,method,uri=URI,**params):
        self.send(method,id=method,params=dict(textDocument=dict(uri=uri),**params))
        response=self.receive()
        assert response["id"]==method,response
        return response["result"]

    def update(self,method,uri=URI,changes=None,**fields):
        params=dict(textDocument=dict(uri=uri,**fields))
        if changes is not None:
            params["contentChanges"]=changes
        self.send("textDocument/"+method,params=params)
        msg=self.receive()
        assert msg["method"]=="textDocument/publishDiagnostics" and "id" not in msg
        assert msg["params"]["uri"]==uri
        return msg["params"]["diagnostics"]

def json_path(c):
    assert c.update("didOpen",version=1,text="{",languageId="json")
    assert not c.update("didChange",version=2,changes=[dict(text='{"雪":true}')])
    assert c.ask("textDocument/documentSymbol")[0]["name"]=="雪"
    assert "雪" in c.ask("textDocument/hover",position=position(0,2))["contents"]
    assert "true" in [x["label"] for x in c.ask("textDocument/completion",position=position(0,7))]
    assert c.ask("textDocument/formatting")[0]["newText"]=='{\n    "雪": true\n}'
    assert not c.update("didClose")


def at(text,index):
    prefix=text[:index]
    return position(prefix.count("\n"),len(prefix.split("\n")[-1].encode("utf-16-le"))//2)

def languages(c):
    kinds={
        "app.json":[20,20], "app.yaml":[20,13,20,20], "app.toml":[3,13,13],
        "app.ini":[3,20], "app.xml":[5,5], "app.properties":[20,20],
        ".editorconfig":[20,3,20], "app.csv":[8,8,8], "app.tsv":[8,8,8],
        "guide.md":[3,3], "index.html":[5,13,5], "theme.css":[5,7],
        "flow.mmd":[3,13,13], "net.dot":[3,13,13], "Dockerfile.dev":[3,13,13],
        "GNUmakefile":[13,12], ".bashrc":[13,12], "CMakeLists.txt":[2,12,12],
        "BUILD.bazel":[12,12,13], "schema.sql":[5,5], "app.graphql":[5,12,5],
        "app.lua":[13,12], "main.tf":[2,5,13], "api.proto":[23,10,11,6],
        "scene.vert":[23,13,12], "scene.wgsl":[23,13,12],
    }
    for filename,(bad,names,label) in json.loads(Path("tests/cases.json").read_text(encoding="utf8")).items():
        uri="file:///D:/demo/"+filename
        text=Path("fixtures",filename).read_bytes().decode()
        assert not c.update("didOpen",uri,version=1,text=text),filename
        symbols=c.ask("textDocument/documentSymbol",uri)
        assert all(s["name"]!="fake" for s in symbols),filename
        for name,kind in zip(names,kinds[filename],strict=True):
            start=text.rindex(name) if name=="Info" else text.index(name)
            expected=dict(start=at(text,start),end=at(text,start+len(name)))
            assert any(s["name"]==name and s["selectionRange"]==expected and s["kind"]==kind for s in symbols),(filename,name,symbols)
            args=dict(position=expected["start"])
            assert name in c.ask("textDocument/hover",uri,**args)["contents"],filename
            target=dict(uri=uri,range=expected)
            definition=c.ask("textDocument/definition",uri,**args)
            assert definition==target,(filename,name,definition,target,symbols)
            assert target in c.ask("textDocument/references",uri,context=dict(includeDeclaration=True),**args)
        assert label in [i["label"] for i in c.ask("textDocument/completion",uri,position=position())],filename
        assert c.update("didChange",uri,version=2,changes=[dict(text=bad)]),filename
        assert not c.update("didChange",uri,version=3,changes=[dict(text=text)]),filename
        assert c.ask("textDocument/documentSymbol",uri)==symbols
        assert not c.update("didClose",uri)


def edits(c):
    other="file:///D:/other.lua"
    text='{"🚀e\u0301":1}\r\n'
    assert not c.update("didOpen",version=1,text=text)
    lua='local count = 1\nprint(count, "count") -- count\n'
    assert not c.update("didOpen",other,version=1,text=lua)
    ref=c.ask("textDocument/references",other,position=position(1,7),context=dict(includeDeclaration=False))
    assert ref==[dict(uri=other,range=dict(start=position(1,6),end=position(1,11)))],ref
    for col in [15,25]:
        assert c.ask("textDocument/definition",other,position=position(1,col)) is None
    def edit(a,b,value):
        return dict(range=dict(start=position(0,a),end=position(0,b)),text=value)
    for version,batch in [(1,[dict(text="")]),(2,[edit(2,6,"ok"),edit(99,99,"")]),(2,[edit(3,4,"")]),(2,[edit(5,2,"")])]:
        c.send("textDocument/didChange",params=dict(textDocument=dict(uri=URI,version=version),contentChanges=batch))
        assert c.ask("textDocument/documentSymbol")[0]["name"]=="🚀e\u0301"
    assert not c.update("didChange",version=2,changes=[edit(2,6,"雪"),edit(5,6,"true"),dict(text="\n",range=dict(start=position(1),end=position(1)))])
    assert c.ask("textDocument/definition",position=position(0,2))["uri"]==URI
    assert c.ask("textDocument/documentSymbol")[0]["name"]=="雪"
    assert c.ask("textDocument/documentSymbol",other)[0]["name"]=="count"
    assert not c.update("didClose",other)
    assert not c.update("didClose")
    c.raw(b"{")
    assert c.receive()["error"]["code"]==-32700
    c.raw(b"{}")
    assert c.receive()["error"]["code"]==-32600
    for method,code in [("missing",-32601),("textDocument/hover",-32602)]:
        c.send(method,id=42,params=dict(textDocument=dict(uri=URI)))
        msg=c.receive()
        assert msg["id"]==42 and msg["error"]["code"]==code


def formatting(c):
    anchor="file:///D:/anchor.json"
    assert not c.update("didOpen",anchor,text='{"stable":1}',version=1)
    cases=[
        ("json",'{"雪":1.234567890123456789e+3,"雪":"\\u0041"}','{\n    "雪": 1.234567890123456789e+3,\n    "雪": "\\u0041"\n}',"{"),
        ("xml",'<?xml version="1.0"?><root xmlns:a="urn:a"><!-- keep --><a:title>雪</a:title></root>',
         '<?xml version="1.0"?>\n<root xmlns:a="urn:a">\n    <!-- keep -->\n    <a:title>雪</a:title>\n</root>',"<a>"),
        ("yaml",'---\nkey:   &x "雪" # keep\ncopy: *x\nbody: |-\n  x:   y\n...\n','---\nkey: &x "雪" # keep\ncopy: *x\nbody: |-\n  x:   y\n...\n','a: ['),
        ("md","#   雪  \n\n    #    code\n- list\n  - item\n| a | b |\n~~~\n#   code\n~~~","# 雪  \n\n    #    code\n- list\n  - item\n| a | b |\n~~~\n#   code\n~~~","~~~js\n#   code")]
    for ext,d in [("csv",","),("tsv","\t")]:
        row=f'\ufeff"name"{d}value{d}last\n"雪"{d}"a{d}""b""\nc"{d}'
        cases.append((ext,row,row.replace('"name"','name').replace('"雪"','雪'),'"bad'))
    for ext,before,after,bad in cases:
        uri="file:///D:/sample."+ext
        for eol,suffix in [("\n",""),("\r\n","\r\n")]:
            source=before.replace("\n",eol)+suffix
            expected=after.replace("\n",eol)+suffix
            c.update("didOpen",uri,text=source,version=1)
            edits=c.ask("textDocument/formatting",uri,options=dict(tabSize=4,insertSpaces=True))
            assert edits==[dict(range=dict(start=position(),end=at(source,len(source))),newText=expected)],(ext,edits,expected)
            c.update("didChange",uri,version=2,changes=[dict(text=edits[0]["newText"],range=edits[0]["range"])])
            assert c.ask("textDocument/formatting",uri)==[],ext
            for version,value in enumerate(["",bad],3):
                c.update("didChange",uri,version=version,changes=[dict(text=value)])
                assert c.ask("textDocument/formatting",uri)==[],ext
            c.update("didClose",uri)
    assert c.ask("textDocument/documentSymbol",anchor)[0]["name"]=="stable"
    c.update("didClose",anchor)

if __name__=="__main__":
    with Client() as client:
        json_path(client)
        languages(client)
        edits(client)
        formatting(client)

    eof=subprocess.run([EXE],input=b"",capture_output=True,timeout=5,check=True,
        creationflags=subprocess.CREATE_NO_WINDOW if os.name=="nt" else 0)
    assert eof.stdout==b""
