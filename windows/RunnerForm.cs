using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Windows.Forms;

namespace V8ToolUi;

/// <summary>Текущие настройки раннера и их изменение. Открывается отдельной копией программы с правами администратора.</summary>
sealed class RunnerForm : Form
{
    readonly Runner.Request request;
    Runner.Current current;
    bool known;
    /// <summary>Показанное совпадает с файлом: проверять можно только записанное.</summary>
    bool clean;

    /// <summary>Настройки сохранялись хотя бы раз.</summary>
    public bool Saved { get; private set; }

    readonly ComboBox platform = Ui.Wide(new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList });
    readonly TextBox user = Ui.Wide(new TextBox());
    readonly TextBox account = Ui.Wide(new TextBox());
    readonly TextBox copies = Ui.Wide(new TextBox());
    readonly ComboBox open = Ui.Wide(new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList });
    readonly TextBox names = Ui.Wide(new TextBox { Multiline = true, Height = 64, ScrollBars = ScrollBars.Vertical, AcceptsReturn = true });
    readonly Label hint = UpdateForm.Note("");
    readonly TextBox name = Ui.Wide(new TextBox());
    readonly Button ok, add, check, openFile;
    readonly Label about, permit;

    public RunnerForm(Runner.Request r, Runner.Current c)
    {
        request = r;
        current = c;
        known = Allowed.Contains(r.Target);
        Ui.Setup(this, "Настройки раннера GitLab", new Size(600, 200));
        FormBorderStyle = FormBorderStyle.FixedDialog;
        MaximizeBox = MinimizeBox = false;
        StartPosition = FormStartPosition.CenterScreen;
        MinimumSize = Size.Empty;
        AutoSize = true;
        AutoSizeMode = AutoSizeMode.GrowAndShrink;

        ok = Ui.Button(c.Target == null ? "Настроить" : "Сохранить", (_, _) => Accept());
        add = Ui.Button("Добавить из релиза", (_, _) => names.Text = string.Join("\r\n", Names.Concat(request.Names).Distinct()));
        var file = Ui.Button("Открыть файл", (_, _) => OpenFile());
        file.Enabled = c.Changed != null;
        openFile = file;
        check = Ui.Button("Проверить…", (_, _) => Check());
        var close = Ui.Button("Закрыть", (_, _) => Close());
        CancelButton = close;

        var all = new TableLayoutPanel { AutoSize = true, Padding = new Padding(12), ColumnCount = 1 };
        all.ColumnStyles.Add(new ColumnStyle(SizeType.Absolute, 580));
        var title = Ui.Label(r.Target);
        title.Font = new Font(Font.FontFamily, Font.Size * 1.3f, FontStyle.Bold);
        all.Controls.Add(title);
        about = Wrapped(About());
        all.Controls.Add(about);
        if (r.Blocked != "") all.Controls.Add(Warning(r.Blocked));

        var grid = new TableLayoutPanel { AutoSize = true, Dock = DockStyle.Fill, ColumnCount = 2 };
        grid.ColumnStyles.Add(new ColumnStyle(SizeType.Absolute, 220));
        grid.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        void Row(string label, Control field)
        {
            var i = grid.RowCount++;
            grid.Controls.Add(Ui.Label(label), 0, i);
            grid.Controls.Add(field, 1, i);
        }
        Row("Платформа:", platform);
        Row("Пользователь базы:", user);
        Row("Учётная запись службы:", account);
        Row("Папка для копий (.dt):", copies);
        Row("Если в базе работают:", open);
        all.Controls.Add(grid);
        all.Controls.Add(UpdateForm.Note("Копия делается, а сеансы закрываются, только если меняется структура базы. Служба — GitLab Runner, права администратора ей не нужны."));
        all.Controls.Add(Ui.Label("Расширения, по одному в строке, в порядке установки:"));
        all.Controls.Add(names);
        all.Controls.Add(hint);
        all.Controls.Add(add);
        permit = Wrapped($"Эту базу ещё не разрешали обновлять. Чтобы разрешить, введите её имя — {r.Base}:");
        permit.Visible = name.Visible = !known;
        all.Controls.Add(permit);
        all.Controls.Add(name);
        var buttons = new TableLayoutPanel { AutoSize = true, Dock = DockStyle.Fill, ColumnCount = 5, Margin = new Padding(0, 10, 0, 0) };
        buttons.ColumnStyles.Add(new ColumnStyle());
        buttons.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        buttons.Controls.Add(file, 0, 0);
        buttons.Controls.Add(check, 2, 0);
        buttons.Controls.Add(ok, 3, 0);
        buttons.Controls.Add(close, 4, 0);
        all.Controls.Add(buttons);
        Controls.Add(all);

        var bin = c.Bin != "" ? c.Bin : r.Platform;
        var found = Platform.Find();
        if (!found.Any(p => Same(p, bin))) found.Insert(0, new Platform { Bin = bin });
        platform.Items.AddRange(found.Cast<object>().ToArray());
        platform.SelectedItem = found.First(p => Same(p, bin));
        user.Text = c.Target != null ? c.User : r.User;
        account.Text = Runner.Account() is { Length: > 0 } service ? service : Runner.Granted();
        copies.Text = c.CopyCommand != "" ? "своя команда: " + c.CopyCommand
            : c.Copies != "" ? c.Copies : r.CopyFolder != "" ? r.CopyFolder : Path.Combine(Runner.Home, "backup");
        copies.Enabled = c.CopyCommand == "";
        open.Items.AddRange(c.NoSessions
            ? new object[] { "сеансами раннер не управляет" }
            : new object[] { "не обновлять", "завершить сеансы" });
        open.SelectedIndex = c.Terminate ? 1 : 0;
        open.Enabled = !c.NoSessions;
        names.Text = string.Join("\r\n", c.Target != null ? c.Names : r.Names.ToArray());
        foreach (var box in new[] { names, account, copies, user }) box.TextChanged += (_, _) => Touch();
        platform.SelectedIndexChanged += (_, _) => Touch();
        open.SelectedIndexChanged += (_, _) => Touch();
        name.TextChanged += (_, _) => Refill();
        clean = c.Target != null;
        Refill();
    }

    static bool Same(Platform p, string bin) => p.Bin.Equals(bin, StringComparison.OrdinalIgnoreCase);

    string About()
    {
        var c = current;
        var s = c.Error != "" ? $"Файл {Runner.Config} не читается: {c.Error}\nНовые настройки его заменят, прежний файл останется рядом."
            : c.Target != null ? $"Раннер настроен. Показано то, что записано в {Runner.Config}, изменён {c.Changed:dd.MM.yyyy HH:mm}."
            : $"Для этой базы раннер ещё не настроен. Настройки появятся в {Runner.Config}, пароль базы туда не попадёт.";
        if (c.Others.Count > 0) s += "\nДругие базы в файле останутся как есть: " + string.Join(", ", c.Others) + ".";
        return s + "\nСлужба GitLab Runner: " + Runner.Service() + ".";
    }

    string[] Names => names.Lines.Select(l => l.Trim()).Where(l => l != "").Distinct().ToArray();

    void Touch()
    {
        clean = false;
        Refill();
    }

    void Refill()
    {
        var missing = request.Names.Except(Names).ToList();
        add.Visible = missing.Count > 0;
        hint.ForeColor = missing.Count > 0 ? Color.FromArgb(130, 20, 20) : SystemColors.GrayText;
        hint.Text = request.Unknown != "" ? "Имена из релиза узнать не удалось: " + request.Unknown
            : missing.Count > 0 ? "В релизе есть ещё: " + string.Join(", ", missing) + ". Раннер откажется ставить релиз, пока их нет в списке."
            : "Все расширения из релиза есть в списке.";
        check.Enabled = clean && known && request.Files.Count > 0;
        var dir = copies.Text.Trim();
        ok.Enabled = request.Blocked == ""
            && Names.Length > 0
            && account.Text.Trim() != ""
            // Корень диска не подходит: раннер получил бы доступ ко всему диску.
            && (!copies.Enabled || (UpdateForm.FullPath(dir) && Path.GetPathRoot(dir) != dir))
            && (known || name.Text.Trim() == request.Base);
    }

    void OpenFile()
    {
        try { using var _ = Process.Start("notepad.exe", Runner.Config); }
        catch (Win32Exception e) { Ui.Error(this, e); return; }
        Close(); // после правки в Блокноте показанное здесь устареет
    }

    void Accept()
    {
        try
        {
            Runner.Apply(request, current, new Runner.Choice
            {
                Bin = ((Platform)platform.SelectedItem).Bin,
                User = user.Text.Trim(),
                Account = account.Text,
                Names = Names,
                Copies = copies.Enabled ? copies.Text.Trim() : null,
                Terminate = open.Enabled ? open.SelectedIndex == 1 : null,
            });
        }
        catch (Exception e) { Ui.Error(this, e); return; }
        Saved = true;
        var first = current.Target == null;
        current = Runner.Load(request);
        known = clean = true;
        permit.Visible = name.Visible = false;
        openFile.Enabled = true;
        ok.Text = "Сохранить";
        about.Text = "Сохранено. " + About();
        Refill();
        if (first) MessageBox.Show(this, $"Настройки записаны: {Runner.Config}\n\nТеперь нажмите «Проверить…»: программа попробует подключиться к базе от имени раннера.\n\nПотом останется:\n"
            + $"1. Установить GitLab Runner службой от имени {account.Text.Trim()}, если его ещё нет.\n"
            + "2. Добавить в GitLab переменную V8TOOL_PASSWORD с паролем базы: Settings → CI/CD → Variables, Masked и Protected.\n"
            + $"3. В конвейере вызывать v8tool с --config {Runner.Config} --target {current.Key}\n\n"
            + "Подробно — в docs/DEPLOY.md на странице проекта.", Text, MessageBoxButtons.OK, MessageBoxIcon.Information);
    }

    /// <summary>Пробует сделать от имени раннера всё, кроме обновления.</summary>
    void Check()
    {
        try
        {
            var who = account.Text.Trim();
            if (Runner.IsSystem(who)) throw new UserError("Служба работает от имени системы, войти под ней нельзя. Проверьте раннер заданием в GitLab, а лучше создайте для службы отдельную учётную запись.");
            if (Updater.Portable) throw new UserError("Программа запущена из распакованного архива, раннеру эта папка может быть недоступна. Установите программу установщиком и повторите.");
            using var f = new CheckForm(who, current.User, current.ClusterUser, SavedPassword(), new Probe.Request
            {
                Target = current.Key, Allowed = request.Target, State = Runner.State ?? "", Files = request.Files,
                Copies = current.Copies == "" ? null : current.Copies, PasswordVariable = current.PasswordVariable,
            });
            f.ShowDialog(this);
        }
        catch (Exception e) { Ui.Error(this, e); }
    }

    /// <summary>Пароль из настроек окна, если он от этого же пользователя этой базы.</summary>
    string SavedPassword()
    {
        try
        {
            var s = Settings.Load();
            return s.Server == request.Server && s.Base == request.Base && s.User == current.User ? s.Password : "";
        }
        catch (Exception e) when (e is UserError or IOException or UnauthorizedAccessException) { return ""; } // окно открыто от имени другого администратора
    }

    static Label Wrapped(string text)
    {
        var l = Ui.Label(text);
        l.MaximumSize = new Size(570, 0);
        return l;
    }

    static Label Warning(string text)
    {
        var l = Wrapped(text);
        l.ForeColor = Color.FromArgb(130, 20, 20);
        return l;
    }
}
