"""Build a reproducible offline model asset from an authorised GGUF. Never uploads."""
from pathlib import Path
from hashlib import sha256, file_digest
import re
from zipfile import ZipFile, ZipInfo, ZIP_STORED
from argparse import ArgumentParser
import json
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
NOTICES = ROOT / 'assets/native/Translation/VoxNexus'
MODEL = 'VoxNexus-MT-0.6B-Q4_0.gguf'
ASSET = 'VoxNexus-MT-0.6B-Q4_0-v1.zip'
RESOURCE = '/jinhuiqian/Mori-models/releases/download/vox-0.6b-q4_0-v1/' + ASSET
PIN = {
    'LICENSE': 'e7dfddce21a6631b28db9f4641e9e57adda3ec77d8f7fad17dc2d7b0b4a36370',
    'GEMMA_TERMS': '8f14717ad1cb6e783cae8dc238640e5e15315ca0cbccba58dd96cc8da5b117a8',
    'NOTICE': '5d65145c1310e96fc41de454f509c698d6b7562f7dae5c7ff3ffa0f6cf553d8a',
    MODEL: '8e5bb02399d158d5d4ddf0f9a705115b60d8c2af4f301de43d2bcea7e2b9cd97',
}

ZIP_SIZE = 362_887_659
ZIP_SHA256 = '2b912eaa2b1d5eb28c56315a9f7dc680a80c8f1205548108b4a69db2f0152097'
HEADER_SIZE = 36_555
HEADER_SHA256 = '5d3fe22ed1fa5058f971359c68bb3cedf34060e254996452addc41a848452999'


def check_sources():
    """Check the release inputs without model access, credentials or network."""
    documents = {name: (NOTICES / name).read_bytes()
                 for name in ('README.txt', 'LICENSE', 'GEMMA_TERMS', 'NOTICE')}
    package = (ROOT / 'scripts/native-package.ps1').read_text(encoding='utf-8')
    for name, data in documents.items():
        if name == 'README.txt':
            continue
        if sha256(data).hexdigest() != PIN[name]:
            raise ValueError('Review the changed model document: ' + name)
        if not any(f"Translation/Licenses/VoxNexus/{name}'" in line and
                   PIN[name].upper() in line for line in package.splitlines()):
            raise ValueError('Windows package notice pin differs: ' + name)
    combined = b'\xef\xbb\xbf' + b'\r\n\r\n'.join(documents.values())
    if not any("Translation/Licenses/VoxNexus-Model.txt'" in line and
               sha256(combined).hexdigest().upper() in line for line in package.splitlines()):
        raise ValueError('Review the combined Windows model notice')
    client = (ROOT / 'apps/rust/mori-windows/src/translation/packages.rs').read_text(encoding='utf-8')
    strings = dict(re.findall(r'const\s+(\w+):\s*&str\s*=\s*"([^"]*)";', client))
    sizes = {name: int(n) for name, n in re.findall(r'const\s+(\w+):\s*u64\s*=\s*([\d_]+);', client)}
    if (strings.get('FILE') != MODEL or strings.get('SHA', '').lower() != PIN[MODEL]
            or strings.get('PREFIX_SHA', '').lower() != HEADER_SHA256
            or strings.get('RESOURCE') != RESOURCE
            or sizes.get('SIZE') != 362_850_848 or sizes.get('PREFIX') != HEADER_SIZE
            or sizes.get('TOTAL') != ZIP_SIZE):
        raise ValueError('Model download contract differs from the reviewed asset')
    print('Verified model notice copies and download revision (offline).')


def verify_release(release):
    """Check a GitHub release response, without a token, downloads or writes."""
    tag = RESOURCE.split('/')[-2]
    if (release.get('tag_name') != tag or release.get('draft') is not False
            or release.get('prerelease') is not False):
        raise ValueError('Expected the published, stable model tag')
    assets = release.get('assets', [])
    if len(assets) != 1:
        raise ValueError('Review the model release asset list')
    asset = assets[0]
    if (asset.get('name') != ASSET or asset.get('state') != 'uploaded'
            or asset.get('browser_download_url') != 'https://github.com' + RESOURCE
            or asset.get('size') != ZIP_SIZE or asset.get('digest') != 'sha256:' + ZIP_SHA256):
        raise ValueError('Model release does not match the client download')

    body = release.get('body') or ''
    notices_url = 'https://github.com/jinhuiqian/Mori-models/blob/' + tag + '/'
    for expected in (
        'Powered by VoxNexus', 'https://huggingface.co/voxnexusai/VoxNexus-MT-0.6B-GGUF',
        'https://voxnexus.ai/community-license/register', '1,000,000',
        'gemma.ai/resources/prohibited_use_policy', '3.2',
        *(notices_url + name for name in ('LICENSE', 'GEMMA_TERMS', 'NOTICE')),
    ):
        if expected not in body:
            raise ValueError('Model release notice needs review: ' + expected)
    if 'enterprise license' not in body.casefold():
        raise ValueError('Missing enterprise license information')
    print('Model release metadata, digest and notice references match. Archive bytes were not downloaded.')


def verify_archive(path):
    """Read a candidate archive in place. Never extract or overwrite model files."""
    if path.stat().st_size != ZIP_SIZE:
        raise ValueError('Unexpected model archive size')
    with path.open('rb') as stream:
        if file_digest(stream, 'sha256').hexdigest() != ZIP_SHA256:
            raise ValueError('Model archive differs from the reviewed distribution')
    with ZipFile(path) as archive:
        if archive.namelist() != list(PIN):
            raise ValueError('Unexpected model archive members or order')
        for name in ('LICENSE', 'GEMMA_TERMS', 'NOTICE'):
            if archive.read(name) != (NOTICES / name).read_bytes():
                raise ValueError('Model archive notice differs: ' + name)
    print('Verified all model archive bytes and the three original notices.')


def prepare(model, folder):
    folder.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(dir=folder) as staging:
        path=Path(staging)/ASSET
        with ZipFile(path, 'w', compression=ZIP_STORED, allowZip64=False) as archive:
            for name, expected in PIN.items():
                entry=ZipInfo(name, (2026,1,1,0,0,0))
                entry.create_system=3
                entry.external_attr=0o100644<<16
                digest=sha256()
                with (model if name==MODEL else NOTICES/name).open('rb') as source, archive.open(entry,'w') as out:
                    while chunk:=source.read(512*1024):
                        digest.update(chunk)
                        out.write(chunk)
                if digest.hexdigest()!=expected:
                    raise ValueError('Wrong revision of '+name)
        offset=entry.header_offset+30+len(MODEL)
        with path.open('rb') as f:
            header=sha256(f.read(offset)).hexdigest()
            if f.read(4)!=b'GGUF':
                raise ValueError('Model not stored verbatim')
        if offset != HEADER_SIZE or header != HEADER_SHA256:
            raise ValueError('Archive layout differs from the Windows downloader')
        verify_archive(path)
        target=folder/ASSET
        if target.exists():
            raise FileExistsError(target)
        path.rename(target)
        print(target)

if __name__=='__main__':
    parser=ArgumentParser(description=__doc__)
    action=parser.add_mutually_exclusive_group(required=True)
    action.add_argument('model',type=Path,nargs='?')
    action.add_argument('--check',action='store_true',help='Check source notices and client pins only')
    action.add_argument('--verify',type=Path,metavar='ZIP',help='Verify a local model archive without extracting it')
    action.add_argument('--release-json', action='store_true',
                        help='Read GitHub model release JSON from stdin and check the published metadata')
    parser.add_argument('--output',type=Path,default=ROOT/'artifacts'/'model-assets')
    args=parser.parse_args()
    check_sources()
    if args.verify:
        verify_archive(args.verify)
    elif args.release_json:
        verify_release(json.load(sys.stdin.buffer))
    elif args.model:
        prepare(args.model,args.output)
