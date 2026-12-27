# SPDX-License-Identifier: AGPL-3.0-only
"""Pack the 3 RGB replays from MiaoStep --atlas as a single offline HTML file."""
import argparse
import base64
import json
from pathlib import Path
import subprocess

def build(folder, dest, reuse=False):
    clips = json.loads((folder / 'clips.json').read_text())
    assert len(clips) == 24
    count = sum(n for n, _ in clips)
    packed = []
    for cat in range(3):
        source = folder / f'cat{cat}.rgb'
        assert source.stat().st_size == 288 * 288 * 3 * count
        if not reuse:
            subprocess.run(['ffmpeg', '-y', '-v', 'error', '-f', 'rawvideo',
                            '-pixel_format', 'rgb24', '-video_size', '288x288',
                            '-i', str(source), '-vf', 'tile=8x4', '-c:v', 'libwebp',
                            '-lossless', '1', '-compression_level', '2', '-fps_mode',
                            'passthrough', str(folder / f'skin{cat}-%02d.webp')], check=True)
        pages = []
        for i in range(1, (count + 31) // 32 + 1):
            b = (folder / f'skin{cat}-{i:02d}.webp').read_bytes()
            assert b[0:4] == b'RIFF' and b[8:16] == b'WEBPVP8L'
            dims = int.from_bytes(b[21:25], 'little')
            assert (1 + (dims & 16383), 1 + ((dims >> 14) & 16383)) == (2304, 1152)
            pages.append(base64.b64encode(b).decode('ascii'))
        packed.append(pages)
    raw = Path(__file__).with_name('gallery.html').read_text(encoding='utf-8')
    dest.write_text(raw.replace('__CLIPS__', json.dumps(clips)).replace('__PACKED__', json.dumps(packed)), encoding='utf-8')
    print(dest.name, len(packed), 'skins x', len(clips), 'clips;', len(packed)*count, 'frames')

if __name__ == '__main__':
    p = argparse.ArgumentParser()
    p.add_argument('folder', type=Path)
    p.add_argument('dest', type=Path)
    p.add_argument('--reuse', action='store_true', help='Use sheets from a previous encode')
    args = p.parse_args()
    build(args.folder, args.dest, args.reuse)
