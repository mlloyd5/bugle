# Security

Bugle can see your screen, so reports about it matter. Please report a vulnerability privately, not in a public issue:
use **Report a vulnerability** under the repository's
[Security tab](https://github.com/mlloyd5/bugle/security/advisories/new).

Say which version you have (*About Bugle* in the menu, or `bugle --version`), what an attacker needs and what they get.
Only the latest release gets fixes.

Worth knowing before you report:

* The agent API and `bugle mcp` let their caller take screenshots, record, and read and write files as you. That is what
  they are for. Reaching the API without its token, from a web page or from another machine is a vulnerability.
* `command` AI providers run the program named in your own config file.
* Pixelate and blur are for looks. Use *black out* or *secure blur* to hide something for good.
