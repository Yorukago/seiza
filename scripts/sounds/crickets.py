import array, math, random, wave
R, N = 44100, 44100 * 15
random.seed(3)
out = [0.0] * N
low = 0.0
for i in range(N):  # a very faint night breeze underneath
    low += 0.03 * (random.uniform(-1, 1) - low)
    out[i] = low * 0.04
# (pitch Hz, seconds between chirps, pulses per chirp, loudness): one near, the others farther off
for f, gap, pulses, a in [(4500, 0.62, 3, 0.5), (4150, 0.87, 4, 0.2), (4850, 0.74, 3, 0.11), (3900, 1.3, 5, 0.07)]:
    t = random.random()
    while t < 14.5:
        for p in range(pulses):
            start, n = int((t + p * 0.028) * R), int(0.017 * R)
            for k in range(n):  # a smooth swell and fall, so no clicks
                out[start + k] += a * math.sin(math.pi * k / n) ** 2 * math.sin(2 * math.pi * f * k / R)
        t += gap * random.uniform(0.9, 1.15) + (random.random() < 0.08) * 1.5  # sometimes one stops to think
for i in range(R // 2):
    out[i] *= i / (R // 2)
    out[-1 - i] *= i / (R // 2)
peak = max(map(abs, out))
with wave.open("crickets.wav", "wb") as w:
    w.setnchannels(1); w.setsampwidth(2); w.setframerate(R)
    w.writeframes(array.array("h", (int(x / peak * 13000) for x in out)).tobytes())
