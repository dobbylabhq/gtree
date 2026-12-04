import os, pty, sys, time, select, pyte
cols, rows = int(sys.argv[2]), int(sys.argv[3])
prompt = sys.argv[1]
out = sys.argv[4]
env = dict(os.environ)
for k in list(env):
    if k.startswith("CLAUDE") or k.startswith("GTREE"):
        env.pop(k)
env["GTREE_FORK"] = "1"
env["TERM"] = "xterm-256color"
if len(sys.argv) > 5: env["CLAUDE_CODE_NO_FLICKER"] = sys.argv[5]
screen = pyte.Screen(cols, rows); stream = pyte.ByteStream(screen)
pid, fd = pty.fork()
if pid == 0:
    os.chdir("/tmp/ccsample/repo")
    import fcntl, termios, struct
    os.execvpe("claude", ["claude", "--permission-mode", "default"], env)
import fcntl, termios, struct
fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
def pump(t):
    end = time.time() + t
    while time.time() < end:
        r,_,_ = select.select([fd],[],[],0.2)
        if r:
            try: d = os.read(fd, 65536)
            except OSError: return
            stream.feed(d)
def text(): return "\n".join(l.rstrip() for l in screen.display)
pump(6)
if "trust" in text().lower():
    # move to "Yes, I trust" : find option
    t = text()
    print("TRUST PROMPT:\n", t[-1500:])
    os.write(fd, b"\x1b[B"); pump(1); os.write(fd, b"\r"); pump(6)
os.write(fd, prompt.encode()); pump(1); os.write(fd, b"\r")
for i in range(60):
    pump(2)
    t = text()
    if "❯ 1." in t and "?" in t: break
pump(2)
open(out, "w").write(text())
print(text())
os.write(fd, b"\x1b"); pump(1); os.kill(pid, 15)
