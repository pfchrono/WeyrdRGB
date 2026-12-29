#!/usr/bin/env python3
"""Checks that every Ukrainian UI text has a translation in web/i18n.json: English always, the other
languages only with --release (between releases new strings carry English alone).
Usage: python3 tools/check_i18n.py [--release] [--keys]   (--keys: only print the keys found)"""
import json, re, sys, os
from html.parser import HTMLParser

sys.stdout.reconfigure(encoding='utf-8')
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CYR = re.compile('[Ѐ-ӿ]')
WORD = re.compile(r'^([^A-Za-zÀ-ɏЀ-ӿ]*)([\s\S]*?)([^A-Za-zÀ-ɏЀ-ӿ.)»]*)$')

def html_keys():
    body = open(os.path.join(ROOT, 'web/index.html'), encoding='utf-8').read()
    script = open(os.path.join(ROOT, 'web/app.js'), encoding='utf-8').read()
    keys = set()
    class P(HTMLParser):
        skip = False
        def handle_endtag(self, tag):
            if tag == 'style':
                self.skip = False
        def handle_data(self, d):
            if self.skip:
                return
            m = WORD.match(d)
            if m and CYR.search(m.group(2)):
                keys.add(m.group(2))
        def handle_starttag(self, tag, attrs):
            if tag == 'style':
                self.skip = True
            for k, v in attrs:
                if k in ('aria-label', 'title', 'placeholder') and v and CYR.search(v):
                    keys.add(v)
    P(convert_charrefs=True).feed(re.sub(r'<!--.*?-->', '', body, flags=re.S))
    code = re.sub(r'(^|[^:])//[^\n]*', r'\1', script)  # not the // of an address
    for m in re.finditer(r"tx\((?:\[([^\]]*)\]|'((?:[^'\\]|\\.)*)')", code):
        if m.group(1):
            keys.update(re.findall(r"'([^']*)'", m.group(1)))
        else:
            keys.add(m.group(2))
    for m in re.finditer(r"n: '([^']*)'", code):
        keys.add(m.group(1))
    # усі інші рядки з кирилицею в коді сторінки (напр. таблиці повідомлень) теж мають переклад
    for m in re.finditer(r"'((?:[^'\\\n]|\\.)*)'", code):
        if CYR.search(m.group(1)):
            keys.add(m.group(1))
    for m in re.finditer(r"\['\w+', '([^']*)', \[", code):
        keys.add(m.group(1))
    return {k for k in keys if CYR.search(k)}

def rgb_keys():
    """English texts of the RGB tab: its part of index.html, rgb.js, and names it gets from the app."""
    read = lambda p: open(os.path.join(ROOT, p), encoding='utf-8').read()
    names = {'Razer Chroma SDK', 'PawnIO', 'Razer Synapse', 'RGB'}
    keys, letters = set(), re.compile('[A-Za-z]{2}')
    class P(HTMLParser):
        def handle_data(self, d):
            m = WORD.match(d)
            if m and letters.search(m.group(2)):
                keys.add(m.group(2))
        def handle_starttag(self, tag, attrs):
            keys.update(v for k, v in attrs if k in ('aria-label', 'title', 'placeholder') and v and letters.search(v))
    P(convert_charrefs=True).feed(read('web/index.html').split('<section class="view" id="rgb">')[1].split('</section>')[0])
    code = re.sub(r'(^|[^:])//[^\n]*', r'\1', read('web/rgb.js'))
    texts = lambda s: {m.replace("\\'", "'") for m in re.findall(r"'((?:[^'\\]|\\.)*)'", s)}
    keys |= {m.replace("\\'", "'") for m in re.findall(r"\b[TX]\('((?:[^'\\]|\\.)*)'", code)}
    keys |= {m for m in re.findall(r"\['\w+', '([^']+)'\]", re.search(r'var FX = (.*?);', code, re.S).group(1))}
    keys |= texts(re.search(r'var KIND = \{(.*?)\};', code).group(1)) | texts(re.search(r'var FEED = \{(.*?)\}', code).group(1))
    keys |= set(re.findall(r'^    \("\w+", "([^"]+)", \(', read('rust/src/rgb/known.rs'), re.M))
    keys |= {n for n in re.findall(r'=> "([^"]+)"', read('rust/src/rgb/service/board.rs').split('#[cfg(test)]')[0]) if not re.search(r'\d$', n)}
    keys |= {m for m in re.findall(r"\['\w+', '([A-Z][^'Ѐ-ӿ]+)'\]", re.search(r'var HK = (.*?);', read('web/app.js'), re.S).group(1))}
    keys |= texts(re.search(r'var MIC_APP = \{(.*?)\};', read('web/app.js'), re.S).group(1)) | {'— choose an app —'}
    keys |= texts(re.search(r'var MIC_ECHO = \{(.*?)\};', read('web/app.js'), re.S).group(1))
    P(convert_charrefs=True).feed(read('web/index.html').split('id="micEchoCard"')[1].split('id="monCard"')[0].split('>', 1)[1].rsplit('<', 1)[0])
    keys |= set(re.findall(r'"([^"]*(?:in the microphone: o|No app chosen)[^"]*)"', read('rust/src/main.rs')))
    keys |= {'Fan %d', 'Board sensor %d', 'Addressable RGB Header %d'}
    return keys - names

def rust_keys():
    # Cyrillic string literals of rust/src outside comments and test modules; format strings
    # ("{} хв") are composed at run time and skipped
    keys = set()
    for dp, _, fs in os.walk(os.path.join(ROOT, 'rust', 'src')):
        for f in fs:
            if not f.endswith('.rs'):
                continue
            src = open(os.path.join(dp, f), encoding='utf-8').read()
            src = src.split('#[cfg(test)]', 1)[0]
            src = re.sub(r'(^|[^:])//[^\n]*', r'\1', src)
            for m in re.finditer(r'"((?:[^"\\\n]|\\.)*)"', src):
                v = m.group(1)
                if CYR.search(v) and '{' not in v:
                    keys.add(v.replace('\\n', '\n'))
    return keys

def main():
    data = json.load(open(os.path.join(ROOT, 'web/i18n.json'), encoding='utf-8'))
    langs = [l['code'] for l in data['langs'] if l['code'] != 'uk']
    keys = html_keys() | rust_keys()
    keys.discard('хв')  # додається в переклади окремо
    if '--keys' in sys.argv:
        for k in sorted(keys):
            print(k)
        return
    release = '--release' in sys.argv
    bad = later = 0
    for k in sorted(keys | {'хв'}):
        m = data['strings'].get(k)
        miss = [l for l in langs if not (m or {}).get(l)]
        if 'en' in miss or (miss and release):
            bad += 1
            print('немає перекладу:', repr(k), miss)
        elif miss:
            later += 1
    rgb = rgb_keys()
    for k in sorted(rgb):
        miss = [l['code'] for l in data['langs'] if l['code'] != 'en' and not data['strings'].get(k, {}).get(l['code'])]
        if miss:
            bad += 1
            print('no translation:', repr(k), miss)
    unused = sorted(set(data['strings']) - keys - rgb - {'хв'})
    for k in unused:
        print('зайвий ключ:', repr(k))
    print(f'ключів: {len(keys) + len(rgb)}, мов: {len(langs) + 1}, проблем: {bad}' + (f', перекласти до релізу: {later}' if later else ''))
    sys.exit(1 if bad else 0)

main()
