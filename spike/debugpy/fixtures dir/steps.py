import sys

def add(a, b):
    total = a + b
    return total

name = input("name? ")
print("hello", name, "tty", sys.stdin.isatty(), sys.stdout.isatty())
x = add(2, 3)
print("x is", x)
sys.exit(7)
