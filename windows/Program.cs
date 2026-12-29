using System;
using System.Net;
using System.Windows.Forms;

namespace V8ToolUi;

static class Program
{
    [STAThread]
    static void Main()
    {
        // На старых системах .NET Framework сам TLS 1.2 не включает.
        ServicePointManager.SecurityProtocol |= SecurityProtocolType.Tls12;
        Application.EnableVisualStyles();
        Application.SetCompatibleTextRenderingDefault(false);
        Application.ThreadException += (_, e) => Ui.Error(null, e.Exception);
        Application.Run(new MainForm());
    }
}
