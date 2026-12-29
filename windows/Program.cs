using System;
using System.Net;
using System.Windows.Forms;

namespace V8ToolUi;

static class Program
{
    [STAThread]
    static void Main(string[] args)
    {
        // На старых системах .NET Framework сам TLS 1.2 не включает.
        ServicePointManager.SecurityProtocol |= SecurityProtocolType.Tls12;
        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);
        Application.ThreadException += (_, e) => Ui.Error(null, e.Exception);
        if (args.Length == 5 && args[0] == "--install")
        {
            Updater.Install(int.Parse(args[1]), args[2], args[3], args[4]);
            return;
        }
        if (args.Length == 2 && args[0] == "--runner")
        {
            using var f = new RunnerForm(Runner.Request.Decode(args[1]));
            Application.Run(f);
            Environment.ExitCode = f.DialogResult == DialogResult.OK ? 0 : 1;
            return;
        }
        if (args.Length == 2 && args[0] == "--cleanup") _ = Updater.Cleanup(args[1]);
        Application.Run(new MainForm());
    }
}
