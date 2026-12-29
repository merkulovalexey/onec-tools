using System;
using System.Net;
using System.Windows.Forms;

namespace V8ToolUi;

static class Program
{
    [STAThread]
    static int Main(string[] args)
    {
        // На старых системах .NET Framework сам TLS 1.2 не включает.
        ServicePointManager.SecurityProtocol |= SecurityProtocolType.Tls12;
        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);
        Application.ThreadException += (_, e) => Ui.Error(null, e.Exception);
        if (args.Length == 5 && args[0] == "--install")
        {
            Updater.Install(int.Parse(args[1]), args[2], args[3], args[4]);
            return 0;
        }
        if (args.Length == 1 && args[0] == "--probe") return Probe.Run();
        if (args.Length == 2 && args[0] == "--runner")
        {
            try
            {
                var request = Runner.Request.Decode(args[1]);
                using var f = new RunnerForm(request, Runner.Load(request));
                Application.Run(f);
                return f.Saved ? 0 : 1;
            }
            catch (Exception e)
            {
                Ui.Error(null, e);
                return 1;
            }
        }
        if (args.Length == 2 && args[0] == "--cleanup") _ = Updater.Cleanup(args[1]);
        Application.Run(new MainForm());
        return 0;
    }
}
