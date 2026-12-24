# Security

## Report a vulnerability

Do not open a public issue for a vulnerability. Use a [private
report](https://github.com/cyclops-ide/rattle-analyzer/security/advisories/new) on GitHub. Give the
version, the operating system and the smallest file that shows the problem.

Only the newest version gets corrections.

## The limits of the server

The server reads projects that the user does not trust. A change must keep these limits:

- The server does not run code, scripts or the build of a project.
- It starts only one process: the same program, as `rattle-analyzer lsp`.
- It does not use the network.
- It does not write a file in a project. It writes the modules of AnTT to `rattle-analyzer` in the
  cache folder of the user. The checker of AnTT also writes to its cache folder.
- A bad file does not stop the server. A file can make one response slow. The next edit of a file
  stops the calculation of that response.

The server can read a file that is not in the workspace. An example is the library of Rattle in an
adjacent folder. An `antt-project.json` can also mount a folder that is not in the workspace.
