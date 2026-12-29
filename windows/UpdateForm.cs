using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Windows.Forms;

namespace V8ToolUi;

/// <summary>Последний шаг перед обновлением: способ, копия и согласия. Без них кнопка «Обновить» недоступна.</summary>
sealed class UpdateForm : Form
{
    readonly Settings settings;
    readonly bool structural, known;
    readonly RadioButton dynamic = Option("Без остановки работы (динамически)");
    readonly RadioButton exclusive = Option("С завершением сеансов");
    readonly NumericUpDown warn = new() { Minimum = 0, Maximum = 60, Width = 50 };
    readonly CheckBox copy = new() { Text = "Выгрузить копию базы (.dt) в папку:", AutoSize = true };
    readonly TextBox folder = Ui.Wide(new TextBox());
    readonly Button browse, ok;
    readonly CheckBox consent = new() { AutoSize = true };
    readonly TextBox name = Ui.Wide(new TextBox());
    readonly Label note = Note("");

    public V8Tool.Way Way => new()
    {
        Dynamic = dynamic.Checked, Approve = consent.Checked, WarnMinutes = (int)warn.Value, CopyTo = Copy ? folder.Text.Trim() : null,
    };

    bool Copy => copy.Checked && !dynamic.Checked;

    public UpdateForm(Settings s, string target, IReadOnlyList<V8Tool.Item> items)
    {
        settings = s;
        structural = items.Any(i => i.structural.Count > 0);
        known = Allowed.Contains(target);
        var lost = items.Sum(i => i.lost.Count);

        Ui.Setup(this, "Обновление базы", new Size(560, 200));
        FormBorderStyle = FormBorderStyle.FixedDialog;
        MaximizeBox = MinimizeBox = ShowInTaskbar = false;
        StartPosition = FormStartPosition.CenterParent;
        MinimumSize = Size.Empty;
        AutoSize = true;
        AutoSizeMode = AutoSizeMode.GrowAndShrink;

        browse = Ui.Button("Обзор…", (_, _) => Browse());
        ok = Ui.Button("Обновить", (_, _) => Accept(target));
        var cancel = Ui.Button("Отмена", (_, _) => Close());
        CancelButton = cancel;

        var all = new TableLayoutPanel { AutoSize = true, Padding = new Padding(12), ColumnCount = 1 };
        all.ColumnStyles.Add(new ColumnStyle(SizeType.Absolute, 540));
        var title = Ui.Label(target);
        title.Font = new Font(Font.FontFamily, Font.Size * 1.3f, FontStyle.Bold);
        all.Controls.Add(title);
        all.Controls.Add(Ui.Label(string.Join("\n", items.Select(i =>
            $"{i.name}: {(i.installed == null ? "нет" : i.old_version ?? "без версии")} → {i.new_version ?? "без версии"}"))));

        all.Controls.Add(dynamic);
        all.Controls.Add(Note(structural
            ? "Недоступно: может измениться структура базы."
            : "Открытые сеансы продолжат работать на прежней версии, новая появится после повторного входа."));
        all.Controls.Add(exclusive);
        var row = Row();
        row.Controls.Add(Note("Вход закроется, а сеансы завершатся через"));
        row.Controls.Add(warn);
        row.Controls.Add(Ui.Label("мин"));
        all.Controls.Add(row);

        all.Controls.Add(copy);
        var where = new TableLayoutPanel { AutoSize = true, ColumnCount = 2, Dock = DockStyle.Fill, Margin = new Padding(18, 0, 0, 0) };
        where.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        where.ColumnStyles.Add(new ColumnStyle());
        where.Controls.Add(folder, 0, 0);
        where.Controls.Add(browse, 1, 0);
        all.Controls.Add(where);
        all.Controls.Add(note);

        if (structural)
        {
            consent.Text = lost > 0
                ? $"Список изменений проверен, пропадающие данные ({lost}) не нужны"
                : "Список изменений проверен, структуру базы можно менять";
            all.Controls.Add(consent);
        }
        if (!known)
        {
            all.Controls.Add(Ui.Label($"Эту базу ещё не разрешали обновлять. Чтобы разрешить, введите её имя — {s.Base}:"));
            all.Controls.Add(name);
        }
        var buttons = Row();
        buttons.Anchor = AnchorStyles.Right;
        buttons.Margin = new Padding(0, 10, 0, 0);
        buttons.Controls.Add(ok);
        buttons.Controls.Add(cancel);
        all.Controls.Add(buttons);
        Controls.Add(all);

        dynamic.Enabled = !structural;
        dynamic.Checked = !structural;
        exclusive.Checked = structural;
        warn.Value = Math.Max(warn.Minimum, Math.Min(warn.Maximum, s.WarnMinutes));
        copy.Checked = s.MakeCopy;
        folder.Text = s.CopyFolder;
        EventHandler changed = (_, _) => Refill();
        dynamic.CheckedChanged += changed;
        copy.CheckedChanged += changed;
        folder.TextChanged += changed;
        consent.CheckedChanged += changed;
        name.TextChanged += changed;
        Refill();
    }

    void Refill()
    {
        warn.Enabled = exclusive.Checked;
        copy.Enabled = exclusive.Checked;
        folder.Enabled = browse.Enabled = Copy;
        note.ForeColor = structural && !Copy ? Color.FromArgb(130, 20, 20) : SystemColors.GrayText;
        note.Text = dynamic.Checked ? "Выгрузка требует закрыть сеансы. При сбое вернётся прежняя конфигурация, данные не затрагиваются."
            : Copy ? "Место на диске и время зависят от размера базы. Старые копии удаляйте сами."
            : structural ? "Без копии вернуть удалённые данные будет нельзя."
            : "При сбое вернётся прежняя конфигурация.";
        ok.Enabled = (!Copy || FullPath(folder.Text.Trim()))
            && (!structural || consent.Checked)
            && (known || name.Text.Trim() == settings.Base);
    }

    /// <summary>`\папка` и `C:папка` зависят от текущего диска и каталога, поэтому не подходят.</summary>
    internal static bool FullPath(string p) =>
        p.IndexOfAny(Path.GetInvalidPathChars()) < 0 && (p.StartsWith(@"\\") || (p.Length > 2 && p[1] == ':' && p[2] == '\\'));

    void Browse()
    {
        using var d = new FolderBrowserDialog { Description = "Папка для копий базы", SelectedPath = folder.Text };
        if (d.ShowDialog(this) == DialogResult.OK) folder.Text = d.SelectedPath;
    }

    void Accept(string target)
    {
        try
        {
            if (!known) Allowed.Add(target);
            if (exclusive.Checked)
            {
                settings.WarnMinutes = (int)warn.Value;
                settings.MakeCopy = copy.Checked;
                settings.CopyFolder = folder.Text.Trim();
                settings.Save();
            }
            DialogResult = DialogResult.OK;
        }
        catch (Exception e) { Ui.Error(this, e); }
    }

    static RadioButton Option(string text) => new() { Text = text, AutoSize = true, Margin = new Padding(3, 8, 3, 0) };

    internal static Label Note(string text)
    {
        var l = Ui.Label(text);
        l.ForeColor = SystemColors.GrayText;
        l.Margin = new Padding(18, 3, 3, 6);
        l.MaximumSize = new Size(510, 0);
        return l;
    }

    static FlowLayoutPanel Row() => new() { AutoSize = true, WrapContents = false, Margin = Padding.Empty };
}
