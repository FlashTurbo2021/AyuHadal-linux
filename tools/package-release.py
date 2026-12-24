#!/usr/bin/env python3
"""Package the committed Hadal Windows x64 runtime for a stable GitHub Release.

Usage: python tools/package-release.py --binary-dir target/release --output ../release
The update ZIP is strictly flat, ZIP_STORED and contains the eight required PE files.
The full ZIP contains the runtime, installer, and only Git-tracked source files.
"""
from pathlib import Path
import argparse, hashlib, re, shutil, struct, subprocess, tomllib, zipfile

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

def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument('--binary-dir', required=True, type=Path)
    args.add_argument('--output', required=True, type=Path)
    a = args.parse_args(); binaries = a.binary_dir.resolve(); out = a.output.resolve()
    assert not out.is_relative_to(ROOT), 'Output must be outside source checkout'
    # Require source to equal the committed revision (generated ignored targets are fine).
    subprocess.run(['git', 'diff', '--quiet', 'HEAD', '--'], cwd=ROOT, check=True)
    build = int(re.search(r'^const BUILD: u16 = (\d+);$', (ROOT/'build.rs').read_text(), re.M)[1]); assert 0<build<65536
    product=tomllib.loads((ROOT/'Cargo.toml').read_text())['package']['version']
    out.mkdir(parents=True, exist_ok=True); runtime = out/'Hadal'; runtime.mkdir(exist_ok=True)
    client = binaries/'hadal.exe'; installer = binaries/'hadal_installer.exe'
    for exe in (client, installer): pe(exe); version(exe, product, build)
    shutil.copy2(client, runtime/'Hadal.exe'); shutil.copy2(installer, out/'HadalInstaller.exe')
    td = ROOT/'tdjson.dll'; pe(td); assert sha(td)==PIN_TDLIB; shutil.copy2(td, runtime/'tdjson.dll')
    for name in FILES[2:]:
        path = ROOT/'native'/name; pe(path)
        assert sha(path)==path.with_suffix('.sha256').read_text().strip().lower(), name
        size = path.with_suffix('.size')
        if size.exists(): assert path.stat().st_size==int(size.read_text().strip()), name
        shutil.copy2(path, runtime/name)
    notes = ROOT/f'BUILD{build}-TESTS.md'; assert notes.is_file(), notes
    test_report = out/f'Hadal-build{build}-tests.md'; shutil.copy2(notes,test_report)
    flat = out/'Hadal-update-Windows-x64.zip'
    with zipfile.ZipFile(flat,'w',zipfile.ZIP_STORED,allowZip64=False) as z:
        for name in FILES:z.write(runtime/name,name)
    with zipfile.ZipFile(flat) as z:
        assert z.namelist()==list(FILES) and z.testzip() is None
        for i in z.infolist():
            assert i.compress_type==zipfile.ZIP_STORED and not i.is_dir() and not (i.flag_bits & 8) and i.file_size==i.compress_size
            assert hashlib.sha256(z.read(i)).hexdigest()==sha(runtime/i.filename)
    source_names = subprocess.check_output(['git','ls-files','-z'],cwd=ROOT).decode().split('\0')
    full = out/f'Hadal-build{build}-Windows-x64.zip'
    with zipfile.ZipFile(full,'w',zipfile.ZIP_DEFLATED,compresslevel=5) as z:
        for name in FILES:z.write(runtime/name,'Hadal/'+name)
        z.write(out/'HadalInstaller.exe','HadalInstaller.exe')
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
    checks=out/'SHA256SUMS.txt'; checks.write_text(''.join(f'{sha(p)}  {p.name}\n' for p in (out/'HadalInstaller.exe',flat,full,test_report)),encoding='ascii')
    print(f'Release v{product}-build.{build}'); print(checks.read_text(),end='')
if __name__=='__main__':main()
