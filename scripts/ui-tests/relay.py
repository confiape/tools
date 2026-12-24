"""Joins two networks through a file: each end listens on one side and connects on the other.
   relay.py listen  PORT SOCKET          connections to 127.0.0.1:PORT go to the file SOCKET
   relay.py connect PORT SOCKET [BYTES]  connections to the file SOCKET go to 127.0.0.1:PORT,
                                         and are cut after BYTES, if given"""
import os
import socket
import sys
import threading

mode, port, path = sys.argv[1], int(sys.argv[2]), sys.argv[3]
limit = int(sys.argv[4]) if len(sys.argv) > 4 else None


def copy(source, target, limit=None):
    total = 0
    try:
        while data := source.recv(1 << 16):
            target.sendall(data)
            total += len(data)
            if limit and total > limit:
                break
        if not (limit and total > limit):
            return target.shutdown(socket.SHUT_WR)
    except OSError:
        pass
    for end in (source, target):
        try:
            end.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass


def join(near):
    far = socket.socket(socket.AF_UNIX) if mode == "listen" else socket.socket()
    try:
        far.connect(path if mode == "listen" else ("127.0.0.1", port))
    except OSError:
        return near.close()
    threading.Thread(target=copy, args=(far, near), daemon=True).start()
    copy(near, far, limit)


if mode == "listen":
    server = socket.create_server(("127.0.0.1", port))
else:
    if os.path.exists(path):
        os.unlink(path)
    server = socket.socket(socket.AF_UNIX)
    server.bind(path)
    server.listen()
while True:
    threading.Thread(target=join, args=(server.accept()[0],), daemon=True).start()
