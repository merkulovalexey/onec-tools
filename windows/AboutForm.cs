using System;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;

namespace V8ToolUi;

/// <summary>Версия программы и её обновление. OK — установка началась, главное окно нужно закрыть.</summary>
sealed class AboutForm : Form
{
    readonly Settings settings;
    readonly Label state = new() { Dock = DockStyle.Fill, TextAlign = ContentAlignment.MiddleLeft };
    readonly CheckBox auto = new() { Text = "Проверять новые версии при запуске", AutoSize = true };
    readonly LinkLabel news = new() { Text = "Что нового", AutoSize = true, Visible = false, Margin = new Padding(3, 6, 3, 6) };
    readonly ProgressBar bar = Ui.Wide(new ProgressBar { Visible = false });
    readonly Button check, install;
    readonly CancellationTokenSource closing = new();

    /// <summary>Найденная новая версия.</summary>
    public Updater.Setup? Found { get; private set; }

    public AboutForm(Settings s, Updater.Setup? found)
    {
        settings = s;
        Ui.Setup(this, "О программе", new Size(460, 210));
        FormBorderStyle = FormBorderStyle.FixedDialog;
        MaximizeBox = MinimizeBox = ShowInTaskbar = false;
        StartPosition = FormStartPosition.CenterParent;

        auto.Checked = s.CheckUpdates;
        auto.CheckedChanged += (_, _) =>
        {
            settings.CheckUpdates = auto.Checked;
            try { settings.Save(); }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { Ui.Error(this, e); }
        };
        news.LinkClicked += (_, _) =>
        {
            try { using var _ = Process.Start(new ProcessStartInfo(Updater.PageOf(Found!.Version)) { UseShellExecute = true }); }
            catch (System.ComponentModel.Win32Exception e) { Ui.Error(this, new UserError("Браузер не открылся: " + e.Message)); }
        };
        check = Ui.Button("Проверить", async (_, _) => await Check());
        install = Ui.Button("Установить…", async (_, _) => await Install());
        var close = Ui.Button("Закрыть", (_, _) => Close());
        CancelButton = close;

        var buttons = new TableLayoutPanel { Dock = DockStyle.Fill, AutoSize = true, ColumnCount = 4 };
        buttons.ColumnStyles.Add(new ColumnStyle());
        buttons.ColumnStyles.Add(new ColumnStyle());
        buttons.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        buttons.Controls.Add(check, 0, 0);
        buttons.Controls.Add(install, 1, 0);
        buttons.Controls.Add(close, 3, 0);

        var all = new TableLayoutPanel { Dock = DockStyle.Fill, Padding = new Padding(10), ColumnCount = 1, RowCount = 6 };
        all.Controls.Add(Ui.Label("v8tool " + Updater.Current));
        all.Controls.Add(auto);
        all.Controls.Add(state);
        all.Controls.Add(news);
        all.Controls.Add(bar);
        all.Controls.Add(buttons);
        for (var i = 0; i < 6; i++) all.RowStyles.Add(i == 2 ? new RowStyle(SizeType.Percent, 100) : new RowStyle());
        Controls.Add(all);

        Show(found, "Новые версии берутся с GitHub.");
        FormClosing += (_, _) => closing.Cancel();
    }

    void Show(Updater.Setup? found, string otherwise)
    {
        Found = found;
        install.Enabled = news.Visible = found != null;
        state.Text = found == null ? otherwise : $"Доступна версия {found.Version}.";
    }

    async Task Check() => await Busy("Проверяю…", async () => Show(await Updater.Find(closing.Token), "Установлена последняя версия."));

    async Task Install()
    {
        if (MessageBox.Show(this, $"Установить версию {Found!.Version}?\n\nПрограмма закроется и откроется снова. Windows спросит разрешение администратора; "
            + "издатель будет указан как неизвестный, потому что программа не подписана.\n\nНастройки сохранятся."
            + (Updater.Portable ? "\n\nСейчас программа запущена из распакованного архива. Новая версия установится в Program Files, эту папку потом можно удалить." : ""),
            Text, MessageBoxButtons.YesNo, MessageBoxIcon.Question) != DialogResult.Yes) return;
        await Busy("Скачиваю…", async () =>
        {
            bar.Visible = true;
            await Updater.Start(Found, new Progress<int>(p => bar.Value = Math.Min(p, 100)), closing.Token);
            DialogResult = DialogResult.OK;
        });
    }

    async Task Busy(string text, Func<Task> work)
    {
        var before = state.Text;
        check.Enabled = install.Enabled = false;
        state.Text = text;
        try { await work(); }
        catch (OperationCanceledException) { }
        catch (Exception e) when (!IsDisposed)
        {
            state.Text = before;
            Ui.Error(this, e);
        }
        finally
        {
            if (!IsDisposed)
            {
                bar.Visible = false;
                check.Enabled = true;
                install.Enabled = Found != null;
            }
        }
    }
}
