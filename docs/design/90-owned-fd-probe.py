import os
import socket
import sys
import tempfile

if len(sys.argv) > 1:
    fd, signal_fd = map(int, sys.argv[1:])
    os.read(signal_fd, 1)
    inherited = socket.socket(fileno=fd)
    print('child_listener_address=' + inherited.getsockname(), flush=True)
    sys.exit(0)

with tempfile.TemporaryDirectory(prefix='sb90-') as directory:
    path = os.path.join(directory, 'owned.sock')
    listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    os.set_inheritable(listener.fileno(), True)
    read_fd, write_fd = os.pipe()
    os.set_inheritable(read_fd, True)
    pid = os.posix_spawn(sys.executable, [sys.executable, __file__, str(listener.fileno()), str(read_fd)], os.environ)
    os.close(read_fd)
    os.set_inheritable(listener.fileno(), False)
    listener.bind(path)
    listener.listen()
    os.write(write_fd, b'x')
    os.close(write_fd)
    _, status = os.waitpid(pid, 0)
    print('child_exit=' + str(os.waitstatus_to_exitcode(status)))
