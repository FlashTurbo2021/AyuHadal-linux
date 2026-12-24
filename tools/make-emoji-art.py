#!/usr/bin/env python3
"""Build a compact alpha palette/RLE pack from official Fluent UI Emoji MIT art.
Input: official archive for the pinned commit (download separately).
Requires Pillow. No source artwork is embedded in the generator itself."""
import io
import json
import re
import sys
import zipfile
import colorsys
from pathlib import Path
from PIL import Image, ImageOps

COMMIT="1ffb34c752ecf5d402f04cfb4b392c77f57c54bc"
root=Path(__file__).resolve().parents[1]
src=Path(sys.argv[1])
z=zipfile.ZipFile(src)
prefix=f"fluentui-emoji-{COMMIT}/"
files=set(z.namelist())
assert prefix+"LICENSE" in files
canonical={}
for line in (root/'assets/emoji-catalog.tsv').read_text(encoding="utf-8").splitlines():
    glyph=line.split('\t',1)[0]
    canonical[glyph.replace('\ufe0f','')]=glyph
TONE_NAMES=['Default','Light','Medium-Light','Medium','Medium-Dark','Dark']

def glyph(codes):
    return ''.join(chr(int(c,16)) for c in codes.split())
def mouth_palette(im, label):
    # The source uses strong violet/magenta for inner mouths on yellow faces.
    # Convert saturated violet to warm deep red/brown, preserving grayscale
    # highlights and spatial shadows. Leave skin, dark pupils and blue tears.
    def f(i,px):
        r,g,b,a=px
        y=(i//im.width)/im.height
        # Do not tint eyes or the upper face. The rotated laughter face
        # places its mouth higher than the upright smileys.
        edge=.32 if label=="rolling on the floor laughing" else .45
        if label=="loudly crying face": edge=.38
        x=(i%im.width)/im.width
        spatial=min(1.,max(0.,(y-edge)/.06))
        if label not in ("rolling on the floor laughing","face with tears of joy"):
            spatial*=min(1.,max(0.,(x-.19)/.08),max(0.,(.81-x)/.08))
        if not a:return px
        h,s,v=colorsys.rgb_to_hsv(r/255,g/255,b/255)
        # Smooth hue/saturation/value windows avoid hard contours at highlights.
        w=min(1.,max(0.,(h-.70)/.055),max(0.,(.995-h)/.055))
        w*=min(1.,max(0.,(s-.19)/.28))*min(1.,max(0.,(v-.20)/.20))
        w*=spatial
        if w<=0:return px
        nr,ng,nb=colorsys.hsv_to_rgb(.028,.55+.13*s, v*(.50+.25*(1.-s)))
        return tuple(round(x*(1-w)+y*255*w) for x,y in zip((r,g,b),(nr,ng,nb)))+(a,)
    im.putdata([f(i,px) for i,px in enumerate(im.getdata())])
    return im

def art(path, meta):
    im=Image.open(io.BytesIO(z.read(path))).convert('RGBA')
    label=meta.get('cldr','')
    # Avoid changing explicitly purple characters and non-yellow/icon art.
    warm=meta.get('group')=='Smileys & Emotion' and ('face' in label or 'eyes' in label or label=='rolling on the floor laughing') and not any(x in label for x in ('horns','alien','purple','ogre','goblin','skull','robot','cold face','hot face','vomiting','nauseated','disguised'))
    if warm: im=mouth_palette(im,label)
    bbox=im.getchannel("A").point(lambda x: 255 if x>3 else 0).getbbox()
    if bbox:im=im.crop(bbox)
    size=56 if meta.get('group')=='Smileys & Emotion' else 36
    fit=ImageOps.contain(im,(size-2,size-2),method=Image.Resampling.LANCZOS)
    tile=Image.new('RGBA',(size,size))
    tile.paste(fit,((size-fit.width)//2,(size-fit.height)//2))
    def bgra(c):
        r,g,b,a=c
        return bytes(((b*a+127)//255,(g*a+127)//255,(r*a+127)//255,a))
    def rle(xs):
        # Runs or literals of byte-valued palette indices or raw BGRA pixels.
        out=bytearray();i=0
        while i<len(xs):
            n=1
            while i+n<len(xs) and xs[i+n]==xs[i] and n<128:n+=1
            if n>=3:
                out.append(0x80|(n-1));out.extend(xs[i]);i+=n;continue
            start=i;i+=n
            while i<len(xs) and i-start<128:
                n=1
                while i+n<len(xs) and xs[i+n]==xs[i] and n<3:n+=1
                if n==3 or i-start+n>128:break
                i+=n
            out.append(i-start-1)
            for x in xs[start:i]:out.extend(x)
        return out
    # Smileys are viewed large as stand-alone messages. Preserve their smooth
    # full-color shading without quantization. Non-face icons at small sizes
    # use a larger palette for a compact, visually faithful footprint.
    if size==56:
        blob=bytes([size,0])+rle([bgra(c) for c in tile.getdata()])
        return blob,tile
    q=tile.quantize(colors=192,method=Image.Quantize.FASTOCTREE)
    indices=bytes(q.getdata())
    rgba=list(q.convert("RGBA").getdata())
    pal=[None]*(max(indices,default=0)+1)
    for k,color in zip(indices,rgba):
        if pal[k] is None:pal[k]=color
    palette=b''.join(bgra(c or (0,0,0,0)) for c in pal)
    blob=bytes([size,len(pal)])+palette+rle([bytes([i]) for i in indices])
    return blob,q.convert('RGBA')

# Group PNGs by their metadata directory.
pngs={}
for path in files:
    if '/assets/' in path and '/3D/' in path and path.endswith('.png'):
        p=path.split('/assets/',1)[1]
        directory=p.split('/',1)[0]
        pngs.setdefault(directory,[]).append(path)

mapping={}
for path in sorted(files):
    if not path.startswith(prefix+'assets/') or not path.endswith('/metadata.json'):
        continue
    meta=json.loads(z.read(path))
    directory=path[len(prefix+'assets/'):].split('/',1)[0]
    choices=pngs.get(directory,[])
    if not choices:continue
    tones=meta.get('unicodeSkintones')
    candidates=[]
    if isinstance(tones,list) and len(tones)==6:
        for tone,code in zip(TONE_NAMES,tones):
            suffix=f'/{tone}/3D/'
            options=[p for p in choices if suffix in p]
            if len(options)==1:candidates.append((code,options[0]))
    else:
        plain=[p for p in choices if p[len(prefix+'assets/'+directory+'/'):].startswith('3D/')]
        if len(plain)==1:candidates.append((meta.get('unicode',''),plain[0]))
        else:
            default=[p for p in choices if '/Default/3D/' in p]
            if len(default)==1:candidates.append((meta.get('unicode',''),default[0]))
    for code,img in candidates:
        try:key=glyph(code).replace('\ufe0f','')
        except ValueError:continue
        if key and key in canonical:
            mapping.setdefault(key,(img,meta))

index=[];data=bytearray()
samples={};sample_chars=['😀','😃','😂','😍','😭','😡','👍','❤️','😮','🤣','🥰','😎','💀','😱','👋','🔥']
for key,(img,meta) in sorted(mapping.items()):
    blob,tile=art(img,meta)
    start=len(data);data.extend(blob)
    index.append((key,start,len(blob)))
    if canonical[key] in sample_chars:samples[canonical[key]]=tile
(root/'assets/emoji-art.bin').write_bytes(data)
(root/'assets/emoji-art-index.tsv').write_text(''.join(f'{key}\t{start}\t{n}\n' for key,start,n in index),encoding='utf-8')
(root/'licenses/FluentUIEmoji-LICENSE.txt').write_bytes(z.read(prefix+'LICENSE'))
print('mapped',len(index),'catalog',len(canonical),'bytes',len(data),'index bytes',(root/'assets/emoji-art-index.tsv').stat().st_size)
if len(sys.argv)>2:
    sheet=Image.new('RGB',(4*96,4*96),(35,35,35))
    for i,c in enumerate(sample_chars):
        if c in samples:
            tile=samples[c].resize((74,74),Image.Resampling.LANCZOS)
            sheet.paste(tile,((i%4)*96+11,(i//4)*96+11),tile)
    sheet.save(sys.argv[2])
