using System;
using System.Drawing;
using System.IO;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;

namespace V8ToolUi;

/// <summary>Спрашивает пароли, запускает <see cref="Probe"/> и показывает результат. Пароли не сохраняются.</summary>
sealed class CheckForm : Form
{
    readonly string account;
    readonly Probe.Request request;
    readonly TextBox windows = Ui.Wide(new TextBox { UseSystemPasswordChar = true });
    readonly TextBox password = Ui.Wide(new TextBox { UseSystemPasswordChar = true });
    readonly TextBox cluster = Ui.Wide(new TextBox { UseSystemPasswordChar = true });
    readonly Label result = new() { Dock = DockStyle.Fill, TextAlign = ContentAlignment.MiddleLeft, Height = 40, Padding = new Padding(8, 0, 8, 0) };
    readonly TextBox log = new() { Dock = DockStyle.Fill, Multiline = true, ReadOnly = true, ScrollBars = ScrollBars.Vertical, BackColor = SystemColors.Window };
    readonly Button start, close;
    CancellationTokenSource? running;

    /// <param name="saved">Пароль базы из настроек окна или пустая строка.</param>
    public CheckForm(string account, string user, string clusterUser, string saved, Probe.Request r)
    {
        this.account = account;
        request = r;
        Ui.Setup(this, "Проверка от имени раннера", new Size(600, 460));
        MaximizeBox = MinimizeBox = ShowInTaskbar = false;
        StartPosition = FormStartPosition.CenterParent;

        start = Ui.Button("Проверить", async (_, _) => await Start());
        close = Ui.Button("Закрыть", (_, _) => { if (running != null) running.Cancel(); else Close(); });
        AcceptButton = start;
        CancelButton = close;

        var grid = new TableLayoutPanel { AutoSize = true, Dock = DockStyle.Fill, ColumnCount = 2 };
        grid.ColumnStyles.Add(new ColumnStyle(SizeType.Absolute, 270));
        grid.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        void Row(string label, Control field)
        {
            var i = grid.RowCount++;
            grid.Controls.Add(Ui.Label(label), 0, i);
            grid.Controls.Add(field, 1, i);
        }
        Row($"Пароль Windows для {account}:", windows);
        if (user != "") Row($"Пароль базы для {user}:", password);
        if (clusterUser != "") Row($"Пароль кластера для {clusterUser}:", cluster);
        password.Text = saved;

        var buttons = new TableLayoutPanel { AutoSize = true, Dock = DockStyle.Fill, ColumnCount = 3 };
        buttons.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        buttons.Controls.Add(start, 1, 0);
        buttons.Controls.Add(close, 2, 0);

        var all = new TableLayoutPanel { Dock = DockStyle.Fill, Padding = new Padding(12), ColumnCount = 1, RowCount = 5 };
        var about = UpdateForm.Note("Программа войдёт под учётной записью раннера и сделает то же, что его задание, кроме самого обновления. База не меняется, пароли не сохраняются.");
        about.Margin = new Padding(3, 3, 3, 6);
        all.Controls.Add(about);
        all.Controls.Add(grid);
        all.Controls.Add(result);
        all.Controls.Add(log);
        all.Controls.Add(buttons);
        for (var i = 0; i < 5; i++) all.RowStyles.Add(i == 3 ? new RowStyle(SizeType.Percent, 100) : new RowStyle());
        Controls.Add(all);
        FormClosing += (_, _) => running?.Cancel();
    }

    async Task Start()
    {
        if (running != null) return;
        running = new CancellationTokenSource();
        start.Enabled = windows.Enabled = password.Enabled = cluster.Enabled = false;
        close.Text = "Отмена";
        log.Clear();
        Say("Проверяю…", SystemColors.Info, SystemColors.InfoText);
        try
        {
            var r = new Probe.Request
            {
                Target = request.Target, Allowed = request.Allowed, State = request.State, Copies = request.Copies, Files = request.Files,
                PasswordVariable = request.PasswordVariable, Password = password.Text, ClusterPassword = cluster.Text,
            };
            var good = await Probe.Start(account, windows.Text, r, s => { if (!IsDisposed) log.AppendText(s + Environment.NewLine); }, running.Token);
            if (IsDisposed) return;
            if (good) Say("Раннер сможет обновлять базу: права, лицензия и вход работают.", Color.FromArgb(217, 240, 221), Color.FromArgb(15, 81, 50));
            else Bad("Раннер не сможет обновить базу. Причина ниже.");
        }
        catch (OperationCanceledException) { if (!IsDisposed) Say("Отменено", SystemColors.Info, SystemColors.InfoText); }
        catch (Exception e) when (!IsDisposed)
        {
            Bad("Проверка не состоялась.");
            log.AppendText((e is UserError or IOException or UnauthorizedAccessException ? e.Message : e.ToString()) + Environment.NewLine);
        }
        finally
        {
            running.Dispose();
            running = null;
            if (!IsDisposed)
            {
                start.Enabled = windows.Enabled = password.Enabled = cluster.Enabled = true;
                close.Text = "Закрыть";
            }
        }
    }

    void Bad(string text) => Say(text, Color.FromArgb(253, 226, 226), Color.FromArgb(130, 20, 20));

    void Say(string text, Color back, Color fore)
    {
        result.Text = text;
        result.BackColor = back;
        result.ForeColor = fore;
    }
}
