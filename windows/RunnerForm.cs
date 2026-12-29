using System;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Windows.Forms;

namespace V8ToolUi;

/// <summary>Настройка раннера. Открывается отдельной копией программы с правами администратора.</summary>
sealed class RunnerForm : Form
{
    readonly Runner.Request request;
    readonly bool known;
    readonly TextBox names = Ui.Wide(new TextBox { Multiline = true, Height = 64, ScrollBars = ScrollBars.Vertical, AcceptsReturn = true });
    readonly TextBox account = Ui.Wide(new TextBox());
    readonly TextBox copies = Ui.Wide(new TextBox());
    readonly TextBox name = Ui.Wide(new TextBox());
    readonly Button ok;

    public RunnerForm(Runner.Request r)
    {
        request = r;
        known = Allowed.Contains(r.Target);
        Ui.Setup(this, "Настройка раннера GitLab", new Size(560, 200));
        FormBorderStyle = FormBorderStyle.FixedDialog;
        MaximizeBox = MinimizeBox = false;
        StartPosition = FormStartPosition.CenterScreen;
        MinimumSize = Size.Empty;
        AutoSize = true;
        AutoSizeMode = AutoSizeMode.GrowAndShrink;

        ok = Ui.Button("Настроить", (_, _) => Accept());
        var cancel = Ui.Button("Отмена", (_, _) => Close());
        CancelButton = cancel;

        var all = new TableLayoutPanel { AutoSize = true, Padding = new Padding(12), ColumnCount = 1 };
        all.ColumnStyles.Add(new ColumnStyle(SizeType.Absolute, 540));
        var title = Ui.Label(r.Target);
        title.Font = new Font(Font.FontFamily, Font.Size * 1.3f, FontStyle.Bold);
        all.Controls.Add(title);
        all.Controls.Add(UpdateForm.Note($"Раннер сможет обновлять эту базу без вас. Настройки для него появятся в {Runner.Config}, пароль базы туда не попадёт. Сама база сейчас не меняется."));
        all.Controls.Add(Ui.Label("Имена расширений, по одному в строке, в порядке установки:"));
        all.Controls.Add(names);
        all.Controls.Add(Ui.Label("Учётная запись Windows, от которой работает служба GitLab Runner:"));
        all.Controls.Add(account);
        all.Controls.Add(UpdateForm.Note("Права администратора ей не нужны."));
        all.Controls.Add(Ui.Label("Папка для копий базы (.dt) перед изменением структуры:"));
        all.Controls.Add(copies);
        if (!known)
        {
            all.Controls.Add(Ui.Label($"Эту базу ещё не разрешали обновлять. Чтобы разрешить, введите её имя — {r.Base}:"));
            all.Controls.Add(name);
        }
        var buttons = new FlowLayoutPanel { AutoSize = true, WrapContents = false, Anchor = AnchorStyles.Right, Margin = new Padding(0, 10, 0, 0) };
        buttons.Controls.Add(ok);
        buttons.Controls.Add(cancel);
        all.Controls.Add(buttons);
        Controls.Add(all);

        names.Text = string.Join("\r\n", r.Names);
        account.Text = Runner.Account();
        copies.Text = r.CopyFolder != "" ? r.CopyFolder : Path.Combine(Runner.Home, "backup");
        foreach (var box in new[] { names, account, copies, name }) box.TextChanged += (_, _) => Refill();
        Refill();
    }

    string[] Names => names.Lines.Select(l => l.Trim()).Where(l => l != "").Distinct().ToArray();

    void Refill()
    {
        var dir = copies.Text.Trim();
        ok.Enabled = Names.Length > 0
            && account.Text.Trim() != ""
            // Корень диска не подходит: раннер получил бы доступ ко всему диску.
            && UpdateForm.FullPath(dir) && Path.GetPathRoot(dir) != dir
            && (known || name.Text.Trim() == request.Base);
    }

    void Accept()
    {
        try
        {
            request.Names = Names.ToList();
            Runner.Apply(request, account.Text, copies.Text.Trim());
        }
        catch (Exception e) { Ui.Error(this, e); return; }
        MessageBox.Show(this, $"Готово: {Runner.Config}\n\nОсталось:\n"
            + $"1. Установить GitLab Runner службой от имени {account.Text.Trim()}, если его ещё нет.\n"
            + "2. Добавить в GitLab переменную V8TOOL_PASSWORD с паролем базы: Settings → CI/CD → Variables, Masked и Protected.\n"
            + $"3. В конвейере вызывать v8tool с --config {Runner.Config} --target {request.Base}\n\n"
            + "Подробно — в docs/DEPLOY.md на странице проекта.", Text, MessageBoxButtons.OK, MessageBoxIcon.Information);
        DialogResult = DialogResult.OK;
        Close();
    }
}
