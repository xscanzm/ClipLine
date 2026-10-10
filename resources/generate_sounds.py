import io
import math
import shutil
import struct
import wave
from pathlib import Path

sounds_dir = Path(r"D:\小项目\截图\tendedero-windows\resources\sounds")
sounds_dir.mkdir(parents=True, exist_ok=True)

def write_wav(path: Path, samples: bytes, rate: int = 44100):
    with wave.open(str(path), 'wb') as wav:
        wav.setnchannels(1)
        wav.setsampwidth(2)
        wav.setframerate(rate)
        wav.writeframes(samples)

# 1. Tink sound (clear chime/bell with harmonic frequencies, 0.28s)
def make_tink():
    rate = 44100
    duration = 0.28
    total = int(rate * duration)
    data = bytearray()
    f1, f2 = 2349.3, 3520.0  # D7, A7
    for i in range(total):
        t = i / rate
        env = math.exp(-15.0 * t)
        val = 0.55 * math.sin(2 * math.pi * f1 * t) + 0.35 * math.sin(2 * math.pi * f2 * t)
        sample = int(val * env * 32767)
        data.extend(struct.pack('<h', max(-32768, min(32767, sample))))
    return bytes(data)

# 2. Pop sound (gentle airy bubble pop, 0.14s)
def make_pop():
    rate = 44100
    duration = 0.14
    total = int(rate * duration)
    data = bytearray()
    for i in range(total):
        t = i / rate
        # downward frequency sweep
        f = 520.0 * math.exp(-32.0 * t) + 110.0
        env = math.exp(-24.0 * t)
        val = 0.85 * math.sin(2 * math.pi * f * t)
        sample = int(val * env * 32767)
        data.extend(struct.pack('<h', max(-32768, min(32767, sample))))
    return bytes(data)

# 3. Trash sound
win_recycle = Path(r"C:\Windows\Media\recycle.wav")
if win_recycle.exists():
    shutil.copy(win_recycle, sounds_dir / "trash.wav")
else:
    # Synthesize paper crumple / thud
    rate = 44100
    duration = 0.25
    total = int(rate * duration)
    data = bytearray()
    import random
    for i in range(total):
        t = i / rate
        noise = (random.random() * 2 - 1) * 0.3
        f = 160.0 * math.exp(-10.0 * t) + 60.0
        env = math.exp(-12.0 * t)
        val = (0.6 * math.sin(2 * math.pi * f * t) + noise) * env
        sample = int(val * 32767)
        data.extend(struct.pack('<h', max(-32768, min(32767, sample))))
    write_wav(sounds_dir / "trash.wav", bytes(data))

write_wav(sounds_dir / "tink.wav", make_tink())
write_wav(sounds_dir / "pop.wav", make_pop())
print("Sound effects successfully created!")
