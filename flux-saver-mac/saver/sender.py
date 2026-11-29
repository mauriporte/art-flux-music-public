"""Test beat for the Mac saver: FXM1 packets (a 2 Hz kick) to one host for N seconds. python -I sender.py HOST [SECONDS]"""
import math, socket, struct, sys, time

host, secs = sys.argv[1], float(sys.argv[2]) if len(sys.argv) > 2 else 30
s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
t0 = time.time()
while time.time() - t0 < secs:
    t = time.time() - t0
    bass = 0.9 if (t * 2) % 1 < 0.15 else 0.2
    s.sendto(b"FXM1" + struct.pack("<4f", bass, 0.4 + 0.2 * math.sin(t), 0.3, 0.5), (host, 47777))
    time.sleep(1 / 60)
