#!/usr/bin/env python3
# Run on Windows against the packaged EXE and its verified sibling DLL.
# No network or user media; generated 4x4 synthetic fixtures only.
import pathlib, subprocess, struct, sys
root=pathlib.Path(__file__).resolve().parent
exe=pathlib.Path(sys.argv[1]).resolve()
for file,meta,ends,colors in [
 ('synthetic-timing.webp',(4,4,3,2),(30,150,220),[(0,0,255,255),(0,128,0,128),(255,0,0,255)]),
 ('synthetic-still.webp',(4,4,1,1),(0,),[(120,60,30,128)])
]:
 data=(root/file).read_bytes()
 p=subprocess.run([str(exe),'--article-webp-worker'],input=data,capture_output=True,timeout=35,check=True)
 b=p.stdout;assert b[:4]==b'AWP1';assert struct.unpack_from('<4I',b,4)==meta
 n=meta[2];assert struct.unpack_from('<'+str(n)+'I',b,20)==ends
 assert b[20+n*4:]==b''.join(bytes(c)*16 for c in colors)
 print('PASS native Windows worker',file,meta,ends)
