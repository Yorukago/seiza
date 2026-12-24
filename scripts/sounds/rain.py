import array, math, random, wave
R, N = 44100, 44100 * 15
random.seed(7)
out = [0.0] * N
low = slow = 0.0
for i in range(N):  # the hiss: noise with the harshest and the rumbliest parts taken off
    n = random.uniform(-1, 1)
    low += 0.22 * (n - low)
    slow += 0.02 * (low - slow)
    out[i] = (low - slow) * 0.55
for _ in range(15 * 90):  # single drops: tiny decaying pings
    at, f, a = random.randrange(N - 600), random.uniform(1200, 5200), random.random() ** 3 * 0.35
    for k in range(600):
        out[at + k] += a * math.exp(-k / 90) * math.sin(2 * math.pi * f * k / R)
fade = R // 2
for i in range(fade):
    out[i] *= i / fade
    out[-1 - i] *= i / fade
peak = max(map(abs, out))
with wave.open("rain.wav", "wb") as w:
    w.setnchannels(1); w.setsampwidth(2); w.setframerate(R)
    w.writeframes(array.array("h", (int(x / peak * 16000) for x in out)).tobytes())
