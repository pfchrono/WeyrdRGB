#!/usr/bin/env python3
"""Writes rust/src/rgb/usb/corsair_models.rs from OpenRGB's lists of Corsair keyboards, mice and mats.
Usage: python -X utf8 tools/corsair_models.py <folder of OpenRGB's sources> <its commit>"""
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, 'rust', 'src', 'rgb', 'usb', 'corsair_models.rs')
KINDS = {'KEYBOARD': 5, 'MOUSE': 6, 'MOUSEMAT': 7, 'HEADSET_STAND': 9}
# columns of the keys in the order of OpenRGB's lists of values, row after row
MAIN = [
    [0, *range(1, 14)],  # ` 1 ... = backspace
    [0, *range(2, 15)],  # tab Q ... ] \
    [0, *range(2, 15)],  # caps A ... ' # enter
    [0, *range(1, 12), 13],  # shift \ Z ... / shift
    [0, 1, 2, 7, 11, 12, 13, 14],
]
NAV = [[15, 16, 17], [15, 16, 17], [], [16], [15, 16, 17]]
PAD = [[18, 19, 20, 21], [18, 19, 20, 21], [18, 19, 20], [18, 19, 20, 21], [18, 20]]
TOP = [0, 2, 3, 4, 5, *range(7, 15), 15, 16, 17]
SIXTY = sum(MAIN, [])
TKL = TOP + sum((m + n for m, n in zip(MAIN, NAV)), [])
FULL = TOP + sum((m + n + p for m, n, p in zip(MAIN, NAV, PAD)), [])
# first generation: layout by product id, else Normal
LAYOUTS = {0x1b2d: 'K95Platinum', 0x1b11: 'K95', 0x1b33: 'K70Lux', 0x1b38: 'K70Mk2', 0x1b49: 'K70Mk2', 0x1b6b: 'K70Mk2', 0x1b55: 'K70Mk2', 0x1b48: 'K70Mk2', 0x1b4f: 'K68'}
NO_LIGHT_CHECK = ('K100', 'K70_PRO_MINI', 'K70_RGB_PRO_V2', 'K65_MINI', 'K70_PRO_OPX')
RECEIVERS = 'SLIPSTREAM'


def read(*path):
    text = open(os.path.join(sys.argv[1], 'Controllers', *path), encoding='utf-8').read()
    return re.sub(r'/\*.*?\*/|//[^\n]*', '', text, flags=re.S)


def numbers(text):
    return [int(x, 0) for x in re.findall(r'0x[0-9a-fA-F]+|\d+', text)]


def array(text, name):
    return numbers(re.search(r'\b%s\s*(?:\[\])?\s*=\s*\{(.*?)\}' % name, text, re.S)[1])


def pids(text):
    return {m[1]: int(m[2], 16) for m in re.finditer(r'#define\s+(CORSAIR_\w+_PID\w*)\s+(0x\w+)', text)}


def detectors(text):
    found = re.findall(r'REGISTER_HID_DETECTOR_(IP|P)\s*\(\s*"([^"]+)",\s*Detect(\w+)Controllers,\s*CORSAIR_VID,\s*(\w+)\s*,([^)]*)\)', text)
    assert len(found) == text.count('REGISTER_HID_DETECTOR')
    return [(name, driver, pid, None if how == 'P' else int(at.split(',')[0]), int(at.split(',')[-1], 16)) for how, name, driver, pid, at in found]


def place(mi, page):
    return '%s, %#x' % ('None' if mi is None else 'Some(%d)' % mi, page)


def pairs(name, about, rows):
    lines = [', '.join('(%d, %d)' % r for r in rows[i:i + 16]) for i in range(0, len(rows), 16)]
    return '/// %s\n#[rustfmt::skip]\nconst %s: &[(u8, u8)] = &[\n%s\n];\n' % (about, name, '\n'.join('    %s,' % l for l in lines))


def matrix(text, name, leds):
    """The column of each LED. Those outside the matrix are the bar along the top."""
    rows = re.search(r'\b%s\s*\[\w+\]\[\w+\]\s*=\s*\{(.*?)\};' % name, text, re.S)[1]
    at = {}
    for row in re.findall(r'\{([^{}]*)\}', rows):
        cells = [c.strip() for c in row.split(',') if c.strip()]
        at.update({int(c): i for i, c in enumerate(cells) if c != 'NA'})
        width = len(cells)
    rest = [i for i in range(leds) if i not in at]
    at.update({led: i * (width - 1) // max(len(rest) - 1, 1) for i, led in enumerate(rest)})
    return [at[i] for i in range(leds)]


def first_generation():
    folder = 'CorsairPeripheralController'
    code, rgb, xt = read(folder, 'CorsairPeripheralController.cpp'), read(folder, 'RGBController_CorsairPeripheral.cpp'), read(folder, 'CorsairK55RGBPROXTController.cpp')
    tables = []
    for name, about, keys, places, leds in [
        ('NORMAL', 'First generation: the number and the column of each key.', 'keys', 'matrix_map', 113),
        ('K70_LUX', 'With the keys above the keypad.', 'keys_k70_mk2', 'matrix_map_k70_lux_rgb', 116),
        ('K70_MK2', 'The same keys in other places.', 'keys_k70_mk2', 'matrix_map_k70_mk2', 116),
        ('K95_PLATINUM', 'With six more keys and a bar of 19 lights.', 'keys_k95_plat', 'matrix_map_k95_platinum', 139),
        ('K95', 'With 18 more keys.', 'keys_k95', 'matrix_map_k95', 135),
    ]:
        values = array(code, keys)[:leds]
        assert len(values) == leds == len(set(values)) and max(values) < 168, name
        tables.append(pairs(name, about, list(zip(values, matrix(rgb, places, leds)))))
    values = array(xt, 'keys')
    assert len(set(values)) == len(values) == 111 and max(values) < 137
    tables.append(pairs('K55_XT', 'K55 RGB PRO XT.', list(zip(values, matrix(read(folder, 'RGBController_CorsairK55RGBPROXT.cpp'), 'matrix_map', len(values))))))
    text = read(folder, 'CorsairPeripheralControllerDetect.cpp')
    raw = open(os.path.join(sys.argv[1], 'Controllers', folder, 'CorsairPeripheralControllerDetect.cpp'), encoding='utf-8').read()
    # the kind is the heading above the lines
    kinds = {}
    for part in re.split(r'\\\*-+\*/', raw):
        head = re.search(r'\| (Keyboards|Mice|Mousemats|Headset Stands|Corsair K55 RGB PRO XT Keyboard)\s*\|\s*$', part)
        kind = {'Keyboards': 5, 'Mice': 6, 'Mousemats': 7, 'Headset Stands': 9, 'Corsair K55 RGB PRO XT Keyboard': 5}.get(head[1]) if head else None
        if kind:
            after = raw[raw.index(part) + len(part):]
            for line in after.split('/*--', 1)[0].splitlines():
                m = re.match(r'REGISTER_HID_DETECTOR_\w+\s*\(\s*"([^"]+)"', line)
                if m:
                    kinds[m[1]] = kind
    ids, rows = pids(text), []
    for name, driver, pid, mi, page in detectors(text):
        number, kind = ids[pid], kinds[name]
        family = {6: 'Mouse', 7: 'Mat', 9: 'Stand'}.get(kind) or ('K55Xt(K55_XT)' if 'XT' in driver else 'K55' if number == 0x1b3d else None)
        if not family:
            layout = LAYOUTS.get(number, 'Normal')
            table = {'Normal': 'NORMAL', 'K68': 'NORMAL', 'K70Lux': 'K70_LUX', 'K70Mk2': 'K70_MK2', 'K95Platinum': 'K95_PLATINUM', 'K95': 'K95'}[layout]
            family = 'Keys(Layout::%s, %s)' % (layout, table)
        rows.append('    spec(%#06x, %d, "%s", %s, %s),' % (number, kind, name, place(mi, page), family))
    return tables, rows


def second_generation():
    folder = 'CorsairPeripheralV2Controller'
    code, ids = read(folder, 'CorsairPeripheralV2Devices.cpp'), pids(read(folder, 'CorsairPeripheralV2Devices.h'))
    base = {'corsair_tkl_values': TKL, 'corsair_full_size_values': FULL, 'corsair_sixty_values': SIXTY}
    values = {name: array(code, name) for name in base}
    layouts, tables, made = {}, [], {}
    for name, first, edits in re.findall(r'keyboard_keymap_overlay_values\s+(\w+)\s*\{\s*KEYBOARD_SIZE::\w+,\s*\{\s*(\w+),\s*\{\s*\}\s*\},\s*\{(.*?)\n    \}\s*\};', code, re.S):
        sixty = first == 'corsair_sixty_values'
        assert len(values[first]) == len(base[first]), first
        keys = dict(zip(values[first], base[first]))
        for row, col, value, key, op in re.findall(r'\{\s*0,\s*(\d+),\s*(\d+),\s*(\d+),\s*("[^"]*"|\w+),\s*\w+,\s*(\w+),\s*\}', edits):
            row, col, value = int(row), int(col), int(value)
            if op == 'KEYBOARD_OPCODE_SWAP_ONLY' and key == 'KEY_EN_UNUSED':
                del keys[value]  # there is no such key
            elif op == 'KEYBOARD_OPCODE_SWAP_ONLY' and value not in keys and not sixty:
                assert (row, col, value) == (5, 11, 112), name
                keys[112] = keys.pop(122)  # right Windows in place of Fn
            else:
                keys[value] = min(col, 21)
        assert edits.count('OPCODE') == len(re.findall(r'\{\s*0,', edits)), name
        rows = list(keys.items())
        rust = re.sub(r'_LAYOUT$', '', name.upper().replace('CORSAIR_', ''))
        same = next((n for n, r in made.items() if r == rows), None)
        if not same:
            made[rust] = rows
            tables.append(pairs('V2_' + rust, 'Second generation: the place of a key in the frame and its column.', rows))
        layouts[name] = 'V2_' + (same or rust)
    zones = {name: int(r) * int(c) for name, r, c in re.findall(r'corsair_v2_zone\s+(\w+)\s*=\s*\{\s*(?:"[^"]*"|\w+),\s*\w+,\s*(\d+),\s*(\d+)\s*\}', code)}
    devices = {}
    for pid, kind, parts, layout, reg, size in re.findall(r'corsair_v2_device\s+\w+\s*=\s*\{\s*(\w+),\s*DEVICE_TYPE_(\w+),\s*\d+,\s*\d+,\s*\{(.*?)\},\s*&?(\w+),\s*(\w+),\s*(\w+)\s*\};', code, re.S):
        devices[pid] = (KINDS[kind], sum(zones[z] for z in re.findall(r'&(\w+)', parts)), layouts.get(layout), int(reg, 0), size)
    assert len(devices) == len(re.findall(r'static const corsair_v2_device\s+\w+\s*=', code)), 'not every device was understood'
    sizes = {'CORSAIR_V2_WRITE_SIZE': 65, 'CORSAIR_V2_PACKET_SIZE': 1025}
    rows, left = [], []
    for name, driver, pid, mi, page in detectors(read(folder, 'CorsairPeripheralV2ControllerDetect.cpp')):
        if RECEIVERS in pid or pid not in devices:
            left.append(name)
            continue
        kind, leds, layout, reg, size = devices[pid]
        assert (kind == 5 or not layout) and reg < 256, name
        how = 'Blocks' if 'Software' in driver else 'Triplets' if any(n in pid for n in NO_LIGHT_CHECK) else 'Ask'
        rows.append('    spec(%#06x, %d, "%s", %s, V2 { how: How::%s, reg: %#04x, size: %d, leds: Leds::%s }),' % (ids[pid], kind, name, place(mi, page), how, reg, sizes.get(size) or int(size, 0), 'Keys(%s)' % layout if layout else 'Row(%d)' % leds))
    return tables, rows, left


def main():
    tables, rows = first_generation()
    tables2, rows2, left = second_generation()
    head = f'''//! Corsair keyboards, mice and mats: where their lights are reached and how they are laid out. Written by
//! tools/corsair_models.py from OpenRGB's CorsairPeripheralController and CorsairPeripheralV2Controller
//! (commit {sys.argv[2][:7]}, GPL-2.0-or-later); do not edit.

use super::corsair::{{Family::*, How, Layout, Leds, Spec, spec}};

'''
    body = '\n'.join(tables + tables2) + '\n/// product, kind, name, interface, usage page, how it is driven\n#[rustfmt::skip]\npub const SPECS: &[Spec] = &[\n' + '\n'.join(rows + rows2) + '\n];\n'
    with open(OUT, 'w', encoding='utf-8', newline='\n') as f:
        f.write(head + body)
    print(len(rows), 'of the first and', len(rows2), 'of the second generation; not driven:', ', '.join(left))


main()
