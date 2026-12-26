"""Plays a game that uses Razer's own library: red, then a picture, then a wave. WeyrdRGB has to run with
"Let games set the lights" on; its log then says that "python" opened Razer's library and sets the lights.

    python tools/chroma_client.py [seconds for each step, 4 without it] [new] [again]

With "new" it opens the library as newer games do (InitSDK). With "again" it closes the library after the red
for 6 s, as Warframe does at times: the red has to stay.
"""
import ctypes
import sys
import time

NONE, CUSTOM, STATIC, WAVE = 0, 2, 4, 6  # Razer's numbers for keyboard effects
RED, BLUE = 0x0000FF, 0xFF0000  # 0xBBGGRR

step = float(sys.argv[1]) if len(sys.argv) > 1 else 4.0
lib = ctypes.WinDLL(r'C:\Windows\System32\RzChromaSDK64.dll')
lib.CreateKeyboardEffect.argtypes = [ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p]


def show(name: str, kind: int, param: object) -> None:
    result = lib.CreateKeyboardEffect(kind, ctypes.byref(param) if param is not None else None, None)
    print(f'{name}: {result}', flush=True)
    time.sleep(step)



class About(ctypes.Structure):
    _fields_ = [('title', ctypes.c_wchar * 256), ('about', ctypes.c_wchar * 1024), ('author', ctypes.c_wchar * 256),
                ('contact', ctypes.c_wchar * 256), ('devices', ctypes.c_uint32), ('category', ctypes.c_uint32)]


def start() -> None:
    if 'new' in sys.argv[2:]:
        about = About('WeyrdRGB test', 'A stand-in for a game', 'WeyrdRGB', 'none', 0x3F, 2)
        print('InitSDK:', lib.InitSDK(ctypes.byref(about)), flush=True)
    else:
        print('Init:', lib.Init(), flush=True)
    time.sleep(2)  # the library asks for leave to send


start()
try:
    show('red', STATIC, ctypes.c_uint32(RED))
    if 'again' in sys.argv[2:]:
        print('UnInit:', lib.UnInit(), flush=True)
        time.sleep(6)
        start()
    grid = (ctypes.c_uint32 * (6 * 22))(*[RED if i % 22 < 11 else BLUE for i in range(6 * 22)])
    show('left red, right blue', CUSTOM, grid)
    show('wave', WAVE, ctypes.c_int(1))
    show('nothing', NONE, None)
finally:
    print('UnInit:', lib.UnInit())
