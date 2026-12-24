#!/usr/bin/env python3
"""Package the committed Hadal Windows x64 runtime for a stable GitHub Release.

Two-step owner signing: --prepare --public-modulus HEX, then --signature FILE --public-modulus HEX.
Owner machine alternative: --signing-key FILE.
The update ZIP is strictly flat, ZIP_STORED and contains the eight required PE files.
The full ZIP contains the runtime, installer, and only Git-tracked source files.
"""
from pathlib import Path
import argparse, base64, hashlib, re, shutil, struct, subprocess, tempfile, tomllib, zipfile

ROOT = Path(__file__).resolve().parents[1]
FILES = ('Hadal.exe', 'tdjson.dll', 'rlottie.dll', 'WebView2Loader.dll', 'ffmpeg.exe', 'ntgcalls.dll', 'hadal_e2e.dll', 'hadal_webp.dll')
PIN_TDLIB = '32a08a95422315259654ef8857c2cebc419d8afa3795af105c84dcf778bf2501'

def sha(path):
    with path.open('rb') as f: return hashlib.file_digest(f, 'sha256').hexdigest()

def pe(path):
    with path.open('rb') as f:
        assert f.read(2) == b'MZ', path
        f.seek(0x3c); offset = struct.unpack('<I', f.read(4))[0]; f.seek(offset)
        assert f.read(4) == b'PE\x00\x00' and struct.unpack('<H', f.read(2))[0] == 0x8664, path

def version(path, product, build):
    a,b,c = (int(x) for x in product.split('.')); assert all(0<=x<65536 for x in (a,b,c))
    data = path.read_bytes(); fixed = struct.pack('<4I', 0xFEEF04BD, 0x10000, (a << 16) | b, (c << 16) | build)
    assert fixed in data and f'{product}.build.{build}'.encode('utf-16le') in data, f'Wrong PE version: {path.name}'
    assert 'Hadal'.encode('utf-16le') in data and 'ProductName'.encode('utf-16le') in data

def normalize_modulus(value):
    text=value.strip().removeprefix('Modulus=')
    if not re.fullmatch(r'[a-fA-F0-9]{768}',text):text=Path(value).read_text(encoding='ascii').strip().removeprefix('Modulus=')
    text=text.lower()
    assert re.fullmatch(r'[0-9a-f]{768}',text) and int(text[0],16)>=8 and int(text[-1],16)%2==1, 'Expected RSA-3072 public modulus'
    return text

def public_pem(modulus):
    def der(tag,data):
        n=len(data);length=bytes([n]) if n<128 else (lambda b:bytes([128+len(b)])+b)(n.to_bytes((n.bit_length()+7)//8,'big'))
        return bytes([tag])+length+data
    raw=bytes.fromhex(normalize_modulus(modulus));key=der(0x30,der(2,b'\0'+raw)+der(2,b'\x01\0\x01'))
    text=base64.b64encode(key).decode()
    return ('-----BEGIN RSA PUBLIC KEY-----\n'+'\n'.join(text[i:i+64] for i in range(0,len(text),64))+'\n-----END RSA PUBLIC KEY-----\n').encode('ascii')

def verify_signature(public,manifest,signature):
    assert signature.is_file() and signature.stat().st_size==384,'Expected RSA signature'
    with tempfile.TemporaryDirectory(prefix='hadal-public-verify-') as tmp:
        pem=Path(tmp)/'public.pem';pem.write_bytes(public_pem(public))
        subprocess.run(['openssl','dgst','-sha256','-verify',str(pem),'-sigopt','rsa_padding_mode:pss','-sigopt','rsa_pss_saltlen:32','-signature',str(signature),str(manifest)],check=True)

def main():
    args=argparse.ArgumentParser(description=__doc__);args.add_argument('--binary-dir',required=True,type=Path);args.add_argument('--output',required=True,type=Path)
    mode=args.add_mutually_exclusive_group(required=True);mode.add_argument('--prepare',action='store_true');mode.add_argument('--signature',type=Path);mode.add_argument('--signing-key',type=Path)
    args.add_argument('--public-modulus',help='RSA-3072 public modulus (768 hex digits or public-only text file)')
    a=args.parse_args();binaries=a.binary_dir.resolve();out=a.output.resolve()
    assert not out.is_relative_to(ROOT),'Output must be outside checkout'
    if a.signing_key:
        key=a.signing_key.resolve();assert key.is_file() and not key.is_relative_to(ROOT) and not key.is_relative_to(out),'Private key must remain outside checkout and release output'
        public=normalize_modulus(subprocess.check_output(['openssl','rsa','-in',str(key),'-noout','-modulus']).decode().split('=',1)[1])
        pub_pem=subprocess.check_output(['openssl','rsa','-in',str(key),'-pubout'])
        assert re.search(r'Exponent:\s+65537\s*\(',subprocess.check_output(['openssl','pkey','-pubin','-text_pub','-noout'],input=pub_pem).decode())
        if a.public_modulus:assert normalize_modulus(a.public_modulus)==public
    else:
        assert a.public_modulus,'--public-modulus required';public=normalize_modulus(a.public_modulus)
    assert public==normalize_modulus(str(ROOT/'assets/release-public-modulus.txt')),'Public modulus must match pinned owner key'
    attach=a.signature is not None
    # Require source to equal the committed revision (generated ignored targets are fine).
    subprocess.run(['git','diff','--quiet','HEAD','--'],cwd=ROOT,check=True)
    assert not subprocess.check_output(['git','status','--porcelain','--untracked-files=all'],cwd=ROOT).strip(),'Commit every source change before packaging'
    build = int(re.search(r'^const BUILD: u16 = (\d+);$', (ROOT/'build.rs').read_text(), re.M)[1]); assert 0<build<65536
    product=tomllib.loads((ROOT/'Cargo.toml').read_text())['package']['version']
    out.mkdir(parents=True,exist_ok=True);runtime=out/'Hadal'
    if attach:assert runtime.is_dir(),'Run --prepare first'
    else:assert not any(out.iterdir()),'Use new empty output directory';runtime.mkdir()
    def stage(src,dst):
        if attach:assert dst.is_file() and not dst.is_symlink() and sha(dst)==sha(src),f'Prepared candidate changed: {dst.name}'
        else:shutil.copy2(src,dst)

    client = binaries/'hadal.exe'; installer = binaries/'hadal_installer.exe'
    for exe in (client,installer):
        pe(exe);version(exe,product,build);assert public.lower().encode() in exe.read_bytes() or public.upper().encode() in exe.read_bytes(),"EXE not built with pinned key"
    stage(client,runtime/'Hadal.exe');stage(installer,out/'HadalInstaller.exe')
    td = ROOT/'tdjson.dll'; pe(td); assert sha(td)==PIN_TDLIB; stage(td,runtime/'tdjson.dll')
    for name in FILES[2:]:
        path = ROOT/'native'/name; pe(path)
        assert sha(path)==path.with_suffix('.sha256').read_text().strip().lower(), name
        size = path.with_suffix('.size')
        if size.exists(): assert path.stat().st_size==int(size.read_text().strip()), name
        stage(path,runtime/name)
    notes = ROOT/f'BUILD{build}-TESTS.md'; assert notes.is_file(), notes
    test_report = out/f'Hadal-build{build}-tests.md'; stage(notes,test_report)
    flat = out/'Hadal-update-Windows-x64.zip'
    if not attach:
        with zipfile.ZipFile(flat,'w',zipfile.ZIP_STORED,allowZip64=False) as z:
            for name in FILES:z.write(runtime/name,name)
    else:assert flat.is_file() and not flat.is_symlink(),'Prepared ZIP missing'
    with zipfile.ZipFile(flat) as z:
        assert z.namelist()==list(FILES) and z.testzip() is None
        for i in z.infolist():
            assert i.compress_type==zipfile.ZIP_STORED and not i.is_dir() and not (i.flag_bits & 8) and i.file_size==i.compress_size
            assert hashlib.sha256(z.read(i)).hexdigest()==sha(runtime/i.filename)
    manifest=out/'Hadal-update-Windows-x64.manifest';signature=out/'Hadal-update-Windows-x64.sig'
    commit=subprocess.check_output(['git','rev-parse','HEAD'],cwd=ROOT).decode().strip()
    body=f'Hadal release manifest v1\nrepository=kpaakeh/Hadal\ntarget=windows-x86_64\nversion=v{product}-build.{build}\ncommit={commit}\nsize={flat.stat().st_size}\npackage=sha256:{sha(flat)}\n'
    i=out/'HadalInstaller.exe';body+=f'installer={i.stat().st_size},sha256:{sha(i)}\n'
    body+=''.join(f'{n}={(runtime/n).stat().st_size},sha256:{sha(runtime/n)}\n' for n in FILES)
    candidate=body.encode('ascii')
    if attach:
        assert manifest.is_file() and not manifest.is_symlink() and manifest.read_bytes()==candidate,'Prepared manifest/commit/candidate changed'
        incoming=a.signature.resolve();verify_signature(public,manifest,incoming)
        if incoming!=signature.resolve():shutil.copy2(incoming,signature)
    else:
        manifest.write_bytes(candidate)
        if a.prepare:print(f'UNSIGNED CANDIDATE — DO NOT PUBLISH\nManifest SHA-256: {sha(manifest)}\n{manifest}');return
        subprocess.run(['openssl','dgst','-sha256','-sign',str(key),'-sigopt','rsa_padding_mode:pss','-sigopt','rsa_pss_saltlen:32','-out',str(signature),str(manifest)],check=True)
    verify_signature(public,manifest,signature)
    source_names = subprocess.check_output(['git','ls-files','-z'],cwd=ROOT).decode().split('\0')
    full = out/f'Hadal-build{build}-Windows-x64.zip'
    with zipfile.ZipFile(full,'w',zipfile.ZIP_DEFLATED,compresslevel=5) as z:
        for name in FILES:z.write(runtime/name,'Hadal/'+name)
        z.write(out/'HadalInstaller.exe','HadalInstaller.exe')
        for p in (flat,manifest,signature):z.write(p,'Offline/'+p.name)
        z.write(notes,'Hadal/Чек-лист.md');z.write(ROOT/'README.md','Hadal/README.md')
        for p in sorted((ROOT/'licenses').glob('*')):
            if p.is_file(): z.write(p,'Hadal/licenses/'+p.name)
        for name in source_names:
            if not name or name=='tdjson.dll': continue # single runtime copy; build.ps1 uses ../Hadal/tdjson.dll
            p=ROOT/name; assert p.is_file() and not p.is_symlink(),name
            assert not any(c in {'.git','.aws','.codex','.agents','target'} for c in Path(name).parts),name
            assert not re.search(r'(^|/)\.env(?:$|\.)|\.(session|sqlite3?|db|pem|key)$',name,re.I),name
            z.write(p,'Hadal-Source/'+name)
    with zipfile.ZipFile(full) as z:
        assert z.testzip() is None
        for name in FILES:assert hashlib.sha256(z.read('Hadal/'+name)).hexdigest()==sha(runtime/name)
    checks=out/'SHA256SUMS.txt'; checks.write_text(''.join(f'{sha(p)}  {p.name}\n' for p in (out/'HadalInstaller.exe',flat,manifest,signature,full,test_report)),encoding='ascii')
    print(f'Release v{product}-build.{build}'); print(checks.read_text(),end='')
if __name__=='__main__':main()
