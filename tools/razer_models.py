#!/usr/bin/env python3
"""Writes rust/src/rgb/usb/razer_models.rs from OpenRGB's list of Razer devices.
Usage: python -X utf8 tools/razer_models.py <folder of OpenRGB's sources> <its commit>"""
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, 'rust', 'src', 'rgb', 'usb', 'razer_models.rs')
KINDS = {'MOTHERBOARD': 0, 'GPU': 2, 'COOLER': 3, 'LEDSTRIP': 4, 'KEYBOARD': 5, 'MOUSE': 6, 'MOUSEMAT': 7, 'HEADSET': 8, 'HEADSET_STAND': 9, 'LIGHT': 11, 'SPEAKER': 12, 'MICROPHONE': 16,
         'ACCESSORY': 17, 'KEYPAD': 18, 'LAPTOP': 19, 'MONITOR': 20}
LEDS = {'RAZER_LED_ID_ZERO': 0, 'RAZER_LED_ID_LOGO': 4, 'RAZER_LED_ID_BACKLIGHT': 5}
MATRIX = {'EXTENDED': 'Extended', 'STANDARD': 'Standard', 'LINEAR': 'Linear'}
# devices with a protocol of their own: how they are driven, LEDs
OWN = {
    'RAZER_TARTARUS_CHROMA_PID': ('Single(&[5])', 1), 'RAZER_DEATHADDER_CHROMA_PID': ('Single(&[1, 4])', 2), 'RAZER_NAGA_EPIC_CHROMA_PID': ('Single(&[1, 5])', 2),
    'RAZER_MAMBA_2012_WIRED_PID': ('Single(&[1])', 1), 'RAZER_MAMBA_2012_WIRELESS_PID': ('Single(&[1])', 1), 'RAZER_ORBWEAVER_CHROMA_PID': ('Orbweaver', None),
    'RAZER_KRAKEN_PID': ('Kraken(0x1008)', None), 'RAZER_KRAKEN_V2_PID': ('Kraken(0x172d)', None),
    'RAZER_KRAKEN_ULTIMATE_PID': ('Kraken(0x172d)', None),
}
# the pump of a cooler hangs on it; it needs two interfaces at once
LEFT_OUT = {'RAZER_HANBO_CHROMA_PID', 'RAZER_CHROMA_ADDRESSABLE_RGB_CONTROLLER_PID'}


def read(path):
    text = open(path, encoding='utf-8').read()
    return re.sub(r'/\*.*?\*/|(?m:^[ \t]*//[^\n]*$)', '', text, flags=re.S)


def main():
    src = os.path.join(sys.argv[1], 'Controllers', 'RazerController')
    pids = {m[1]: int(m[2], 16) for m in re.finditer(r'#define (RAZER_\w+_PID)\s+(0x\w+)', read(os.path.join(src, 'RazerDevices.h')))}
    device = r'razer_device \w+\s*=\s*\{\s*"[^"]+",\s*(\w+),\s*DEVICE_TYPE_(\w+),\s*RAZER_MATRIX_TYPE_(\w+),\s*(\w+),\s*(\w+),\s*(\d+),\s*(\d+),'
    devices = {m[1]: m.groups()[1:] for m in re.finditer(device, read(os.path.join(src, 'RazerDevices.cpp')))}
    detector = r'REGISTER_HID_DETECTOR_(IPU|PU|I)\s*\(\s*"([^"]+)",\s*Detect(\w+)Controllers,\s*RAZER_VID,\s*(\w+)\s*,([^)]*)\)'
    rows, seen = [], set()
    for how, name, driver, pid, at in re.findall(detector, read(os.path.join(src, 'RazerControllerDetect.cpp'))):
        at = [int(x, 16) for x in at.split(',')]
        if pid in LEFT_OUT or pid not in devices or ('NOMMO' in pid and pid in seen):
            continue  # the second pair of lines for the Nommos is for Linux and macOS
        seen.add(pid)
        kind, matrix, transaction, led, r, c = devices[pid]
        r, c = int(r), int(c)
        if driver == 'RazerKrakenV3':
            how_driven = 'KrakenV3'
        elif driver == 'RazerKrakenV4':
            how_driven = 'KrakenV4(%s)' % ('0x80' if 'WIRELESS' in pid else '0')
        elif pid in OWN:
            how_driven, leds = OWN[pid]
            r, c = (1, leds) if leds else (r, c)
        else:
            how_driven = MATRIX[matrix]
            assert 5 + 3 * c <= 80 and (how_driven != 'Linear' or r == 1 and 3 * c <= 0x30 + 15), (name, r, c)
        where = 'usage(%#x, %#x)' % tuple(at) if how == 'PU' else 'at(%d, None)' % at[0] if how == 'I' else 'at(%d, Some((%#x, %#x)))' % tuple(at)
        rows.append('    spec(%#06x, %d, "%s", %s, %s, %#04x, %d, %d, %d),' % (pids[pid], KINDS[kind], name, where, how_driven, int(transaction, 0), LEDS.get(led, 0), r, c))
    head = f'''//! Razer devices: where their lights are reached and how they are laid out. Written by tools/razer_models.py
//! from OpenRGB's RazerDevices.cpp and RazerControllerDetect.cpp (commit {sys.argv[2][:7]}, GPL-2.0-or-later); do not edit.

use super::razer::{{Matrix::*, Spec, at, spec, usage}};

/// product, kind, name, interface, how it is driven, transaction, LED of the brightness, rows, columns
#[rustfmt::skip]
pub const SPECS: &[Spec] = &[
'''
    with open(OUT, 'w', encoding='utf-8', newline='\n') as f:
        f.write(head + '\n'.join(rows) + '\n];\n')
    print(len(rows), 'interfaces,', len(seen), 'products; not driven:', ', '.join(sorted(set(devices) - seen)))


main()
