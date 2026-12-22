"""Runs in an xterm and writes down every key and mouse press it gets, for test_window.py."""
import sys
import termios
import tty

old = termios.tcgetattr(0)
tty.setraw(0)
sys.stdout.write("\x1b[?1000h\x1b[?1006h")  # report presses, with the character cell they hit
sys.stdout.flush()
with open(sys.argv[1], "ab", buffering=0) as got:
    try:
        while byte := sys.stdin.buffer.raw.read(1):
            got.write(byte)
    finally:
        termios.tcsetattr(0, termios.TCSADRAIN, old)
