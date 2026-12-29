using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;

namespace V8ToolUi;

/// <summary>Показывает, чем релиз отличается от базы. Базу не меняет.</summary>
sealed class MainForm : Form
{
    Settings settings = new();
    /// <summary>Файлы, выбранные с диска; null — берём релиз из списка.</summary>
    string[]? local;
    CancellationTokenSource? running;
    V8Tool.Plan? plan;

    readonly Label target = Ui.Wide(new Label { AutoEllipsis = true, Height = 20, TextAlign = ContentAlignment.MiddleLeft });
    readonly ComboBox release = Ui.Wide(new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList });
    readonly Label verdict = new() { Dock = DockStyle.Fill, TextAlign = ContentAlignment.MiddleLeft, Height = 40, Padding = new Padding(8, 0, 8, 0) };
    readonly ListView items = new() { Dock = DockStyle.Fill, View = View.Details, FullRowSelect = true, HideSelection = false, MultiSelect = false };
    readonly TreeView details = new() { Dock = DockStyle.Fill, ShowNodeToolTips = true };
    readonly ProgressBar bar = new() { Width = 160, Visible = false, Anchor = AnchorStyles.Right };
    readonly Label status = new() { AutoSize = false, Dock = DockStyle.Fill, AutoEllipsis = true, TextAlign = ContentAlignment.MiddleLeft };
    readonly Button setup, refresh, open, check, cancel;

    public MainForm()
    {
        Ui.Setup(this, "Обновление 1С", new Size(820, 560));
        StartPosition = FormStartPosition.CenterScreen;

        setup = Ui.Button("Настройки…", async (_, _) => await OpenSettings());
        refresh = Ui.Button("Обновить список", async (_, _) => await LoadReleases());
        open = Ui.Button("Файлы с диска…", (_, _) => PickFiles());
        check = Ui.Button("Проверить", async (_, _) => await Check());
        cancel = Ui.Button("Отмена", (_, _) => running?.Cancel());
        cancel.Enabled = false;
        release.SelectedIndexChanged += (_, _) => Forget();

        var top = new TableLayoutPanel { Dock = DockStyle.Fill, AutoSize = true, ColumnCount = 4 };
        top.ColumnStyles.Add(new ColumnStyle());
        top.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        top.ColumnStyles.Add(new ColumnStyle());
        top.ColumnStyles.Add(new ColumnStyle());
        top.Controls.Add(Ui.Label("База:"), 0, 0);
        top.Controls.Add(target, 1, 0);
        top.Controls.Add(setup, 2, 0);
        top.Controls.Add(Ui.Label("Релиз:"), 0, 1);
        top.Controls.Add(release, 1, 1);
        top.Controls.Add(refresh, 2, 1);
        top.Controls.Add(open, 3, 1);

        items.Columns.Add("Расширение", 240);
        items.Columns.Add("В базе", 110);
        items.Columns.Add("В релизе", 110);
        items.Columns.Add("Отличий", 80);
        items.Columns.Add("Структура БД", 220);
        items.SelectedIndexChanged += (_, _) => ShowDetails();
        var split = new SplitContainer { Dock = DockStyle.Fill, Orientation = Orientation.Horizontal, Size = new Size(780, 360), SplitterDistance = 110 };
        split.Panel1.Controls.Add(items);
        split.Panel2.Controls.Add(details);

        var bottom = new TableLayoutPanel { Dock = DockStyle.Fill, AutoSize = true, ColumnCount = 4 };
        bottom.ColumnStyles.Add(new ColumnStyle());
        bottom.ColumnStyles.Add(new ColumnStyle());
        bottom.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        bottom.ColumnStyles.Add(new ColumnStyle());
        bottom.Controls.Add(check, 0, 0);
        bottom.Controls.Add(cancel, 1, 0);
        bottom.Controls.Add(status, 2, 0);
        bottom.Controls.Add(bar, 3, 0);

        var all = new TableLayoutPanel { Dock = DockStyle.Fill, Padding = new Padding(10), ColumnCount = 1, RowCount = 4 };
        all.RowStyles.Add(new RowStyle());
        all.RowStyles.Add(new RowStyle());
        all.RowStyles.Add(new RowStyle(SizeType.Percent, 100));
        all.RowStyles.Add(new RowStyle());
        all.Controls.Add(top);
        all.Controls.Add(verdict);
        all.Controls.Add(split);
        all.Controls.Add(bottom);
        Controls.Add(all);

        Forget();
        Shown += async (_, _) => await Start();
        FormClosing += (_, _) => running?.Cancel();
    }

    async Task Start()
    {
        try
        {
            await V8Tool.EnsureVersion();
            settings = Settings.Load();
        }
        catch (Exception e)
        {
            Ui.Error(this, e);
            Close();
            return;
        }
        ShowTarget();
        if (!settings.BaseReady) await OpenSettings();
        else if (settings.GitLabReady) await LoadReleases();
    }

    void ShowTarget() => target.Text = !settings.BaseReady
        ? "не выбрана — откройте настройки"
        : $@"{settings.Server}\{settings.Base}" + (settings.User == "" ? "" : $", пользователь {settings.User}");

    async Task OpenSettings()
    {
        using (var f = new SettingsForm(settings))
            if (f.ShowDialog(this) != DialogResult.OK) return;
        ShowTarget();
        Forget();
        if (settings.GitLabReady) await LoadReleases();
    }

    async Task LoadReleases()
    {
        if (!settings.GitLabReady)
        {
            Ui.Error(this, new UserError("Укажите GitLab в настройках или выберите файлы с диска."));
            return;
        }
        await Busy("Получаю список релизов…", async stop =>
        {
            var found = await new GitLab(settings.GitLabUrl, settings.Project, settings.Token).Releases(stop);
            local = null;
            release.Items.Clear();
            release.Items.AddRange(found.Cast<object>().ToArray());
            if (found.Count > 0) release.SelectedIndex = 0;
            status.Text = found.Count == 0 ? "Релизов с архивом нет" : $"Релизов: {found.Count}";
        });
    }

    void PickFiles()
    {
        using var d = new OpenFileDialog { Filter = "Конфигурации и расширения|*.cfe;*.cf", Multiselect = true, Title = "Файлы для проверки" };
        if (d.ShowDialog(this) != DialogResult.OK) return;
        var text = "С диска: " + string.Join(", ", d.FileNames.Select(Path.GetFileName));
        release.Items.Insert(0, text);
        release.SelectedIndex = 0;
        local = d.FileNames;
    }

    async Task Check()
    {
        if (!settings.BaseReady) { await OpenSettings(); return; }
        var chosen = release.SelectedItem as GitLab.Release;
        if (chosen == null && local == null)
        {
            Ui.Error(this, new UserError("Выберите релиз или файлы с диска."));
            return;
        }
        Forget();
        await Busy("", async stop =>
        {
            var work = Path.Combine(Path.GetTempPath(), "v8tool-ui-" + Guid.NewGuid().ToString("N"));
            Directory.CreateDirectory(work);
            try
            {
                IReadOnlyList<string> files = local!;
                if (chosen != null)
                {
                    status.Text = "Скачиваю релиз…";
                    bar.Style = ProgressBarStyle.Continuous;
                    files = await new GitLab(settings.GitLabUrl, settings.Project, settings.Token)
                        .Download(chosen, work, new Progress<int>(p => bar.Value = Math.Min(p, 100)), stop);
                }
                bar.Style = ProgressBarStyle.Marquee;
                status.Text = "Сравниваю с базой. Сама база не меняется";
                plan = await V8Tool.MakePlan(settings, files, work, stop);
                ShowPlan(plan);
                status.Text = "Проверено в " + DateTime.Now.ToString("HH:mm");
            }
            finally
            {
                try { Directory.Delete(work, true); }
                catch (IOException) { } // антивирус ещё держит файл; каталог временный
                catch (UnauthorizedAccessException) { }
            }
        });
    }

    async Task Busy(string text, Func<CancellationToken, Task> work)
    {
        if (running != null) return;
        var controls = new Control[] { setup, refresh, open, check, release };
        foreach (var c in controls) c.Enabled = false;
        cancel.Enabled = bar.Visible = true;
        bar.Value = 0;
        bar.Style = ProgressBarStyle.Marquee;
        status.Text = text;
        running = new CancellationTokenSource();
        try { await work(running.Token); }
        catch (OperationCanceledException) { if (!IsDisposed) status.Text = "Отменено"; }
        catch (Exception e) when (!IsDisposed)
        {
            status.Text = "";
            Ui.Error(this, e);
        }
        finally
        {
            running.Dispose();
            running = null;
            if (!IsDisposed)
            {
                foreach (var c in controls) c.Enabled = true;
                cancel.Enabled = bar.Visible = false;
            }
        }
    }

    /// <summary>План относится к одной базе и одному релизу: при смене любого из них он больше не показывается.</summary>
    void Forget()
    {
        plan = null;
        items.Items.Clear();
        details.Nodes.Clear();
        Say("Нажмите «Проверить», чтобы увидеть, что изменится в базе. Сама база при этом не меняется.", SystemColors.Info, SystemColors.InfoText);
    }

    void Say(string text, Color back, Color fore)
    {
        verdict.Text = text;
        verdict.BackColor = back;
        verdict.ForeColor = fore;
    }

    void ShowPlan(V8Tool.Plan p)
    {
        var lost = p.items.Sum(i => i.lost.Count);
        if (lost > 0) Say($"Пропадут данные: {lost}. Посмотрите список ниже и убедитесь, что они не нужны.", Color.FromArgb(253, 226, 226), Color.FromArgb(130, 20, 20));
        else if (p.code == 4) Say("Может измениться структура базы. Удаляемых данных не найдено, но сужение типа реквизита так не распознать.", Color.FromArgb(255, 243, 205), Color.FromArgb(102, 77, 3));
        else if (p.code == 3) Say("Есть отличия, структура базы не меняется.", Color.FromArgb(217, 240, 221), Color.FromArgb(15, 81, 50));
        else Say("База уже обновлена: отличий нет.", Color.FromArgb(217, 240, 221), Color.FromArgb(15, 81, 50));

        foreach (var i in p.items)
        {
            var structure = i.lost.Count > 0 ? $"пропадут данные: {i.lost.Count}"
                : i.installed == null ? "новое расширение"
                : i.structural.Count > 0 ? $"может измениться: {i.structural.Count}" : "не меняется";
            items.Items.Add(new ListViewItem(new[]
            {
                i.name,
                i.installed == null ? "нет" : i.old_version ?? "без версии",
                i.new_version ?? "без версии",
                i.installed == null ? "" : i.changes.Count.ToString(),
                structure,
            }) { Tag = i });
        }
        if (items.Items.Count > 0) items.Items[0].Selected = true;
    }

    void ShowDetails()
    {
        details.BeginUpdate();
        details.Nodes.Clear();
        if (items.SelectedItems.Count == 1 && items.SelectedItems[0].Tag is V8Tool.Item i)
        {
            IEnumerable<string> Of(string sign) => i.changes.Where(c => c.change == sign).Select(c => c.path);
            Add("Пропадут данные", i.lost);
            Add("Может измениться структура БД", i.structural);
            Add("Добавлено", Of("+"));
            Add("Удалено", Of("-"));
            Add("Изменено", Of("~"));
            if (i.Same) details.Nodes.Add("Отличий нет");
            else if (i.installed == null) details.Nodes.Add("Расширения в базе ещё нет, оно будет установлено целиком");
            if (details.Nodes.Count > 0) details.Nodes[0].EnsureVisible();
        }
        details.EndUpdate();
    }

    void Add(string title, IEnumerable<string> list)
    {
        var children = list.Select(x => new TreeNode(x)).ToArray();
        if (children.Length == 0) return;
        var node = new TreeNode($"{title}: {children.Length}", children);
        details.Nodes.Add(node);
        node.Expand();
    }
}
