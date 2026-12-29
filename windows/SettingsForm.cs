using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;

namespace V8ToolUi;

/// <summary>База и GitLab. Сохранённые пароль и токен не показываются: пустое поле оставляет прежнее значение.</summary>
sealed class SettingsForm : Form
{
    readonly Settings settings;
    readonly TextBox server = Ui.Wide(new TextBox());
    readonly ComboBox platform = Ui.Wide(new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList });
    readonly ComboBox infobase = Ui.Wide(new ComboBox());
    readonly TextBox user = Ui.Wide(new TextBox());
    readonly TextBox password = Ui.Wide(new TextBox { UseSystemPasswordChar = true });
    readonly TextBox url = Ui.Wide(new TextBox());
    readonly TextBox project = Ui.Wide(new TextBox());
    readonly TextBox token = Ui.Wide(new TextBox { UseSystemPasswordChar = true });
    readonly Label status = new() { AutoSize = false, Dock = DockStyle.Fill, TextAlign = ContentAlignment.MiddleLeft, AutoEllipsis = true };
    readonly Button find, check;
    readonly CancellationTokenSource closing = new();

    /// <summary>Настройки сохранены, и нужно открыть настройку раннера.</summary>
    public bool Runner { get; private set; }

    public SettingsForm(Settings s)
    {
        settings = s;
        Ui.Setup(this, "Настройки", new Size(560, 480));
        FormBorderStyle = FormBorderStyle.FixedDialog;
        MaximizeBox = MinimizeBox = ShowInTaskbar = false;
        StartPosition = FormStartPosition.CenterParent;

        find = Ui.Button("Найти базы", async (_, _) => await FindBases());
        check = Ui.Button("Проверить", async (_, _) => await CheckGitLab());
        var baseGrid = Grid();
        Row(baseGrid, "Сервер 1С:", server);
        Row(baseGrid, "Платформа:", platform);
        Row(baseGrid, "База:", infobase, find);
        Row(baseGrid, "Пользователь:", user);
        Row(baseGrid, "Пароль:", password);
        var gitGrid = Grid();
        Row(gitGrid, "Адрес:", url);
        Row(gitGrid, "Проект:", project);
        Row(gitGrid, "Токен:", token, check);

        var runnerGrid = new TableLayoutPanel { Dock = DockStyle.Fill, AutoSize = true, ColumnCount = 2 };
        runnerGrid.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        runnerGrid.ColumnStyles.Add(new ColumnStyle());
        runnerGrid.Controls.Add(Ui.Label("Чтобы базу обновлял GitLab, без этого окна"), 0, 0);
        runnerGrid.Controls.Add(Ui.Button("Настройки раннера…", (_, _) => SetUpRunner()), 1, 0);

        var ok = Ui.Button("Сохранить", (_, _) => Save());
        var cancel = Ui.Button("Отмена", (_, _) => Close());
        CancelButton = cancel;
        AcceptButton = ok;
        var buttons = new TableLayoutPanel { Dock = DockStyle.Fill, ColumnCount = 3, AutoSize = true };
        buttons.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        buttons.Controls.Add(status, 0, 0);
        buttons.Controls.Add(ok, 1, 0);
        buttons.Controls.Add(cancel, 2, 0);

        var all = new TableLayoutPanel { Dock = DockStyle.Fill, Padding = new Padding(10), RowCount = 5 };
        all.Controls.Add(Group("База", baseGrid));
        all.Controls.Add(Group("Релизы GitLab", gitGrid));
        all.Controls.Add(Group("Автоматическое обновление", runnerGrid));
        all.Controls.Add(new Panel { Height = 1 });
        all.Controls.Add(buttons);
        all.RowStyles.Add(new RowStyle());
        all.RowStyles.Add(new RowStyle());
        all.RowStyles.Add(new RowStyle());
        all.RowStyles.Add(new RowStyle(SizeType.Percent, 100));
        all.RowStyles.Add(new RowStyle());
        Controls.Add(all);

        server.Text = s.Server;
        infobase.Text = s.Base;
        user.Text = s.User;
        url.Text = s.GitLabUrl;
        project.Text = s.Project;
        if (s.PasswordData != "") Hint(password);
        if (s.TokenData != "") Hint(token);
        foreach (var p in Platform.Find()) platform.Items.Add(p);
        platform.SelectedItem = platform.Items.Cast<Platform>().FirstOrDefault(p => p.Bin.Equals(s.Platform, StringComparison.OrdinalIgnoreCase))
            ?? platform.Items.Cast<Platform>().FirstOrDefault();
        if (platform.Items.Count == 0) status.Text = "Платформа 1С на этом компьютере не найдена";
        FormClosing += (_, _) => closing.Cancel();
    }

    /// <summary>Подсказка «сохранён» вместо пустого поля; исчезает при вводе.</summary>
    static void Hint(TextBox box)
    {
        box.UseSystemPasswordChar = false;
        box.ForeColor = SystemColors.GrayText;
        box.Text = "сохранён";
        box.Tag = "hint";
        box.Enter += (_, _) =>
        {
            if (box.Tag == null) return;
            box.Tag = null;
            box.Text = "";
            box.ForeColor = SystemColors.WindowText;
            box.UseSystemPasswordChar = true;
        };
    }

    /// <summary>Введённое значение или null, если поле не трогали или оставили пустым.</summary>
    static string? Typed(TextBox box) => box.Tag != null || box.Text == "" ? null : box.Text;

    static GroupBox Group(string text, Control inside)
    {
        var g = new GroupBox { Text = text, Dock = DockStyle.Fill, AutoSize = true, Padding = new Padding(8, 4, 8, 8) };
        g.Controls.Add(inside);
        return g;
    }

    static TableLayoutPanel Grid()
    {
        var t = new TableLayoutPanel { Dock = DockStyle.Fill, AutoSize = true, ColumnCount = 3, RowCount = 0 };
        t.ColumnStyles.Add(new ColumnStyle(SizeType.Absolute, 130));
        t.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        t.ColumnStyles.Add(new ColumnStyle());
        return t;
    }

    static void Row(TableLayoutPanel t, string label, Control field, Button? action = null)
    {
        var i = t.RowCount++;
        t.Controls.Add(Ui.Label(label), 0, i);
        t.Controls.Add(field, 1, i);
        if (action != null) t.Controls.Add(action, 2, i);
        else t.SetColumnSpan(field, 2);
    }

    async Task FindBases()
    {
        if (platform.SelectedItem is not Platform p) { status.Text = "Сначала выберите платформу"; return; }
        await Busy(find, "Запрашиваю список баз у сервера 1С…", async () =>
        {
            var found = await V8Tool.Bases(p, server.Text.Trim(), closing.Token);
            var typed = infobase.Text;
            infobase.Items.Clear();
            infobase.Items.AddRange(found.Select(b => (object)b.name).ToArray());
            infobase.Text = typed;
            if (found.Count > 0) infobase.DroppedDown = true;
            return $"Найдено баз: {found.Count}";
        });
    }

    async Task CheckGitLab() => await Busy(check, "Проверяю доступ к GitLab…", async () =>
    {
        var gitlab = new GitLab(url.Text.Trim(), project.Text.Trim(), Typed(token)?.Trim() ?? settings.Token);
        var releases = await gitlab.Releases(closing.Token);
        if (releases.Count == 0) return "Доступ есть, но релизов с архивом нет";
        await gitlab.CheckDownload(releases[0], closing.Token);
        return $"Доступ есть, файлы доступны, релизов: {releases.Count}";
    });

    async Task Busy(Button b, string text, Func<Task<string>> work)
    {
        b.Enabled = false;
        status.Text = text;
        try { status.Text = await work(); }
        catch (OperationCanceledException) { }
        catch (Exception e) when (!IsDisposed)
        {
            status.Text = "";
            Ui.Error(this, e);
        }
        finally { if (!IsDisposed) b.Enabled = true; }
    }

    void SetUpRunner()
    {
        if (server.Text.Trim() == "" || platform.SelectedItem == null || infobase.Text.Trim() == "")
        {
            status.Text = "Сначала укажите сервер, платформу и базу";
            return;
        }
        Runner = true;
        Save();
    }

    void Save()
    {
        settings.Server = server.Text.Trim();
        settings.Platform = (platform.SelectedItem as Platform)?.Bin ?? "";
        settings.Base = infobase.Text.Trim();
        // Пароль относится к прежнему пользователю: у другого он свой.
        if (settings.User != user.Text.Trim()) settings.PasswordData = "";
        settings.User = user.Text.Trim();
        if (Typed(password) is { } p) settings.Password = p;
        if (settings.GitLabUrl != url.Text.Trim()) settings.TokenData = "";
        settings.GitLabUrl = url.Text.Trim();
        settings.Project = project.Text.Trim();
        if (Typed(token) is { } t) settings.Token = t.Trim();
        settings.Save();
        DialogResult = DialogResult.OK;
    }
}
