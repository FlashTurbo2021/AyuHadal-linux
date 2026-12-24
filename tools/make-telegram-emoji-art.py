#!/usr/bin/env python3
"""Convert upstream Telegram Desktop sprite tiles into Hadal's RLE format.
Inputs: emoji.txt from the matching lib_ui revision, emoji_1..8.webp from
Telegram Desktop. The source files are not changed. See assets/README.md.
"""
from pathlib import Path
import sys,re
from PIL import Image,ImageOps
root=Path(__file__).resolve().parents[1]; d=Path(sys.argv[1]);
parts=re.split(r'(?:={8,}|-{8,})',(d/'emoji.txt').read_text(encoding='utf-8'))
keys=re.findall(r'"([^"\n]*)"',parts[0])+re.findall(r'"([^"\n]*)"',parts[3])
keys=list(dict.fromkeys(k.replace('\ufe0f','')for k in keys))
sprites=[Image.open(d/f'emoji_{i}.webp').convert('RGBA')for i in range(1,9)]
assert len(keys)==3900 and all(im.width==32*72 and im.height%72==0 for im in sprites)
assert len(keys)<=sum(im.height//72*32 for im in sprites)
def rle(seq):
 out=bytearray();i=0
 while i<len(seq):
  n=1
  while n<128 and i+n<len(seq)and seq[i+n]==seq[i]:n+=1
  if n>=3:out.append(128+n-1);out.extend(seq[i]);i+=n;continue
  start=i;i+=n
  while i<len(seq)and i-start<128:
   if i+2<len(seq)and seq[i]==seq[i+1]==seq[i+2]:break
   i+=1
  out.append(i-start-1)
  for x in seq[start:i]:out.extend(x)
 return out
def bgra(c):
 r,g,b,a=c;return bytes(((b*a+127)//255,(g*a+127)//255,(r*a+127)//255,a))
data=bytearray();index=[]
for i,key in enumerate(keys):
 j=i%512;x=j%32*72;y=j//32*72
 tile=sprites[i//512].crop((x,y,x+72,y+72)).resize((56,56),Image.Resampling.LANCZOS)
 # Full-color faces preserve gradient & smile geometry; other art is 36px.
 if i<150:blob=bytes([56,0])+rle([bgra(c)for c in tile.getdata()])
 else:
  tile=tile.resize((36,36),Image.Resampling.LANCZOS);q=tile.quantize(colors=192,method=Image.Quantize.FASTOCTREE);ix=list(q.getdata());pal=[None]*(max(ix)+1)
  for k,c in zip(ix,q.convert('RGBA').getdata()):pal[k]=c
  blob=bytes([36,len(pal)])+b''.join(bgra(c or (0,0,0,0))for c in pal)+rle([bytes([j]) for j in ix])
 index.append(f'{key}\t{len(data)}\t{len(blob)}\n');data.extend(blob)
(root/'assets/emoji-art.bin').write_bytes(data);(root/'assets/emoji-art-index.tsv').write_text(''.join(index),encoding='utf-8')
print(len(keys),len(data))
