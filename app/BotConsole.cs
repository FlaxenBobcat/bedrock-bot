// The program people double-click. It starts console.js without a window, opens
// its page, and sits by the clock for as long as the console runs, so there's
// always something to see and a way to quit. build-app.js compiles this with
// the compiler that comes with Windows, which only knows C# 5.

using System;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Net;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Windows.Forms;
using Microsoft.Win32;

[assembly: AssemblyTitle("Bot Console")]
[assembly: AssemblyProduct("Bot Console")]
[assembly: AssemblyVersion("1.0.0.0")]

static class Program {
  static readonly string Here = AppDomain.CurrentDomain.BaseDirectory.TrimEnd('\\');
  static readonly string Data = Path.Combine(Here, "data");
  static readonly string Bots = Path.Combine(Data, "bots");
  static readonly string Node = Path.Combine(Here, "app\\node.exe");
  static readonly string Script = Path.Combine(Here, "app\\console.js");
  static int port;

  [STAThread]
  static void Main() {
    Application.EnableVisualStyles();
    if (!File.Exists(Node) || !File.Exists(Script)) {
      Say("The rest of the program isn't next to this file.\n\nUnpack the whole zip first (right-click it, then “Extract All”), and start BotConsole from the unpacked folder.");
      return;
    }
    // Once per folder: a second double-click only opens the window again.
    string id;
    using (var sha = SHA256.Create()) id = BitConverter.ToString(sha.ComputeHash(Encoding.UTF8.GetBytes(Here.ToLowerInvariant())), 0, 8);
    bool first;
    using (var mutex = new Mutex(true, "Local\\BotConsole-" + id, out first)) {
      if (!first) {
        if (WaitForConsole(null)) OpenWindow();
        else Say("Bot Console is busy starting or closing. Try again in a moment.");
        return;
      }
      Process mine = null;
      if (Ask("GET", "/api/app", null, 1500) == null) {
        try { Directory.CreateDirectory(Bots); File.WriteAllText(Path.Combine(Data, "test.tmp"), ""); File.Delete(Path.Combine(Data, "test.tmp")); } catch (Exception) {
          Say("Bot Console can't save anything in its folder:\n" + Here + "\n\nMove the folder somewhere of your own, such as Documents, and start it from there.");
          return;
        }
        try { File.Delete(Path.Combine(Data, "running.json")); } catch (IOException) { }
        try { mine = StartConsole(); } catch (Exception e) {
          Say("Windows would not start the program:\n" + e.Message);
          return;
        }
        if (!WaitForConsole(mine)) {
          Say("Bot Console could not start. This file says why:\n" + Path.Combine(Data, "console.log"));
          try { if (!mine.HasExited) mine.Kill(); } catch (Exception) { }
          return;
        }
      }
      OpenWindow();
      Application.Run(new Tray(mine));
      GC.KeepAlive(mutex);
    }
  }

  static Process StartConsole() {
    var start = new ProcessStartInfo(Node, "\"" + Script + "\"");
    start.WorkingDirectory = Path.Combine(Here, "app");
    start.UseShellExecute = false;
    start.CreateNoWindow = true;
    var env = start.EnvironmentVariables;
    env["CONSOLE_APP"] = "1";
    env["CONSOLE_DATA"] = Bots;
    env["CONSOLE_CONFIG"] = Path.Combine(Data, "settings.json");
    // Settings meant for someone's own Node.js would get in the way.
    foreach (var name in new[] { "NODE_OPTIONS", "NODE_PATH", "CONSOLE_BOT_SCRIPT" }) env.Remove(name);
    return Process.Start(start);
  }

  static bool WaitForConsole(Process mine) {
    for (var end = DateTime.UtcNow.AddSeconds(40); DateTime.UtcNow < end; Thread.Sleep(200)) {
      if (Ask("GET", "/api/app", null, 1500) != null) return true;
      if (mine != null && mine.HasExited) return false;
    }
    return false;
  }

  // Asks the console of this folder. null when it isn't there.
  public static string Ask(string method, string url, string body, int ms) {
    try {
      var running = Regex.Match(File.ReadAllText(Path.Combine(Data, "running.json")), "\"port\":(\\d+)");
      if (!running.Success) return null;
      port = int.Parse(running.Groups[1].Value);
      var answer = Send(method, url, body, ms);
      // Another program, or another copy, may have that port by now.
      var folder = "\"folder\":\"" + Bots.Replace("\\", "\\\\") + "\"";
      if (url == "/api/app" && answer.IndexOf(folder, StringComparison.OrdinalIgnoreCase) < 0) return null;
      return answer;
    } catch (Exception e) {
      if (e is IOException || e is WebException || e is UnauthorizedAccessException) return null;
      throw;
    }
  }

  public static string Send(string method, string url, string body, int ms) {
    var request = (HttpWebRequest)WebRequest.Create("http://127.0.0.1:" + port + url);
    request.Method = method;
    request.Proxy = null;
    request.Timeout = request.ReadWriteTimeout = ms;
    request.KeepAlive = false;
    if (body != null) {
      request.Headers["x-panel"] = "1";
      request.ContentType = "application/json";
      var bytes = Encoding.UTF8.GetBytes(body);
      using (var stream = request.GetRequestStream()) stream.Write(bytes, 0, bytes.Length);
    }
    using (var response = request.GetResponse())
    using (var reader = new StreamReader(response.GetResponseStream(), Encoding.UTF8)) return reader.ReadToEnd();
  }

  public static void OpenWindow() {
    var url = "http://localhost:" + port + "/";
    if (Environment.GetEnvironmentVariable("BOTCONSOLE_NO_WINDOW") == "1") return; // for tests
    foreach (var root in new[] { Registry.CurrentUser, Registry.LocalMachine }) {
      using (var key = root.OpenSubKey("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\msedge.exe")) {
        var edge = key == null ? null : key.GetValue(null) as string;
        if (edge == null || !File.Exists(edge = edge.Trim('"'))) continue;
        try { Process.Start(edge, "--app=" + url + " --window-size=1280,900"); return; } catch (Exception) { }
      }
    }
    try { Process.Start(url); } catch (Exception) { Say("Open this address in your browser:\n" + url); }
  }

  public static void Say(string text) {
    MessageBox.Show(text, "Bot Console", MessageBoxButtons.OK, MessageBoxIcon.Information);
  }
}

// The icon by the clock.
class Tray : ApplicationContext {
  readonly NotifyIcon icon = new NotifyIcon();
  readonly System.Windows.Forms.Timer timer = new System.Windows.Forms.Timer();
  readonly Process console;
  int missed, bots, windows;
  bool told, busy;

  public Tray(Process mine) {
    console = mine;
    icon.Icon = Icon.ExtractAssociatedIcon(Application.ExecutablePath);
    icon.Text = "Bot Console";
    var menu = new ContextMenuStrip();
    menu.Items.Add("Open Bot Console", null, delegate { Program.OpenWindow(); });
    menu.Items.Add("Quit…", null, delegate { Quit(); });
    icon.ContextMenuStrip = menu;
    icon.MouseClick += delegate(object sender, MouseEventArgs e) { if (e.Button == MouseButtons.Left) Program.OpenWindow(); };
    icon.BalloonTipClicked += delegate { Program.OpenWindow(); };
    icon.Visible = true;
    timer.Interval = 2000;
    timer.Tick += delegate { Look(); };
    timer.Start();
  }

  void Look() {
    if (busy) return;
    var state = Program.Ask("GET", "/api/app", null, 1500);
    if (state == null) {
      var gone = console != null && console.HasExited;
      if (!gone && ++missed < 5) return;
      var crashed = gone && console.ExitCode != 0;
      Close();
      if (crashed) Program.Say("Bot Console stopped by itself. Bots that were playing still are: start it again to see them.\n\nWhat happened is in the file data\\console.log.");
      return;
    }
    missed = 0;
    bots = Number(state, "bots");
    var before = windows;
    windows = Number(state, "windows");
    icon.Text = bots == 0 ? "Bot Console" : "Bot Console: " + bots + (bots == 1 ? " bot" : " bots") + " running";
    if (before > 0 && windows == 0 && bots > 0 && !told) {
      told = true;
      icon.ShowBalloonTip(10000, "Your bots are still playing", "Click this icon by the clock to open Bot Console again. Right-click it to quit.", ToolTipIcon.Info);
    }
  }

  static int Number(string json, string name) {
    var m = Regex.Match(json, "\"" + name + "\":(\\d+)");
    return m.Success ? int.Parse(m.Groups[1].Value) : 0;
  }

  void Quit() {
    if (busy) return;
    busy = true;
    var what = "leave";
    if (bots > 0) {
      var answer = MessageBox.Show("Should the bots leave the server too?\n\nYes: they leave, then Bot Console quits.\nNo: they keep playing. Start Bot Console again to make them leave.", "Quit Bot Console", MessageBoxButtons.YesNoCancel, MessageBoxIcon.Question);
      if (answer == DialogResult.Cancel) { busy = false; return; }
      if (answer == DialogResult.No) what = "stay";
    }
    try { Program.Send("POST", "/api/quit", "{\"bots\":\"" + what + "\"}", 25000); } catch (WebException e) {
      if (e.Response != null) Program.Say("A bot did not leave, so Bot Console stays open. Try again in a moment.");
    }
    busy = false;
  }

  void Close() {
    timer.Stop();
    icon.Visible = false;
    icon.Dispose();
    ExitThread();
  }
}
