BOT CONSOLE
Runs helper bots on a Minecraft Bedrock server, from a page on your own PC.

STARTING
1. Unpack the whole zip (right-click it, "Extract All"). Don't run it from
   inside the zip. Nothing is installed, and no admin rights are needed.
2. Double-click BotConsole.exe in the unpacked folder.
3. Say which server to join, press "Test connection", then "Save".
4. Name a bot and press "Add bot".

WINDOWS WILL PROBABLY WARN YOU
This program isn't signed, because a certificate costs money. The first time,
Windows may show a blue box, "Windows protected your PC", naming an unknown
publisher. Your browser may also warn about the download. Those warnings mean
Windows can't tell who made it. Only go on ("More info", then "Run anyway")
if you got the zip from someone you trust. If you aren't sure, don't run it.
On some PCs, Smart App Control or a school or work policy blocks it entirely.

WHAT YOU NEED
- Windows 10 or 11, 64-bit.
- A Minecraft Bedrock server, version @GAME@ or 1.26.71, that you may
  bring bots to.
- "Offline" sign-in needs online-mode=false on the server. Only do that on a
  server that isn't open to the internet, as anyone could then use any name.
- "Microsoft account" needs one account per bot. You sign in on Microsoft's
  own page with a code; this program never asks for a password. With servers
  from 1.26.70 on, it only works if the server is on this PC, because the
  sign-in would otherwise travel unprotected.

CLOSING
- With no bots running, closing the window closes everything.
- With bots running, they play on, and there's an icon by the clock (perhaps
  behind the small arrow). Click it to open the window, right-click to quit.
- "Quit" asks whether the bots should leave the server too. If they stay,
  Windows lists each group of up to 12 as "Node.js" in Task Manager. Start
  BotConsole again to see them and make them leave.

YOUR FILES
Settings, logs, queues and Microsoft sign-ins are in the "data" folder next to
BotConsole.exe, so you can move the whole folder, for instance on a USB stick.
Quit first, and let the bots leave. If you've used a Microsoft account, keep
that folder to yourself: whoever has it can play as that account. Don't pass
on a copy of the program with your "data" folder in it.
(Edge keeps the window's size and which bots you ticked in its own profile.)

To remove the program, quit it and delete the folder.

IF SOMETHING GOES WRONG
- data\console.log is the program's own log, and data\bots\<name>\bot.log is
  each bot's.
- The page only works on this PC. Other computers can't reach it.

GOOD MANNERS
The bots never fight people who didn't ask. Only bring them to servers whose
owner is happy with it.

LICENCES
This program uses the work of others: Node.js, bedrock-protocol, minecraft-data
and more. See the "licenses" folder. The first time you open a bot, it
downloads the pictures of armour from Mojang's samples on GitHub, and later
checks once a day for newer ones. By downloading them you agree to the
Minecraft licence: https://www.minecraft.net/en-us/eula
Not an official Minecraft product. Not approved by or associated with Mojang
or Microsoft.
