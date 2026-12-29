using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using System.Windows.Forms;

namespace V8ToolUi;

/// <summary>Показывает, чем релиз отличается от базы, и обновляет её после подтверждения в <see cref="UpdateForm"/>.</summary>
sealed class MainForm : Form
{
    Settings settings = new();
    /// <summary>Файлы, выбранные с диска; null — берём релиз из списка.</summary>
    string[]? local;
    CancellationTokenSource? running;
    V8Tool.Checked? plan;
    /// <summary>Идёт обновление базы: его нельзя отменить.</summary>
    bool updating;
    /// <summary>Список заполняет программа, а не пользователь.</summary>
    bool filling;

    static readonly Color GoodBack = Color.FromArgb(217, 240, 221), GoodFore = Color.FromArgb(15, 81, 50);
    static readonly Color WarnBack = Color.FromArgb(255, 243, 205), WarnFore = Color.FromArgb(102, 77, 3);
    static readonly Color BadBack = Color.FromArgb(253, 226, 226), BadFore = Color.FromArgb(130, 20, 20);

    readonly Label target = Ui.Wide(new Label { AutoEllipsis = true, Height = 20, TextAlign = ContentAlignment.MiddleLeft });
    readonly ComboBox release = Ui.Wide(new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList });
    readonly Label verdict = new() { Dock = DockStyle.Fill, TextAlign = ContentAlignment.MiddleLeft, Height = 40, Padding = new Padding(8, 0, 8, 0) };
    readonly ListView items = new() { Dock = DockStyle.Fill, View = View.Details, FullRowSelect = true, HideSelection = false, MultiSelect = false };
    readonly TreeView details = new() { Dock = DockStyle.Fill, ShowNodeToolTips = true };
    readonly ProgressBar bar = new() { Width = 160, Visible = false, Anchor = AnchorStyles.Right };
    readonly Label status = new() { AutoSize = false, Dock = DockStyle.Fill, AutoEllipsis = true, TextAlign = ContentAlignment.MiddleLeft };
    readonly TextBox log = new() { Dock = DockStyle.Fill, Multiline = true, ReadOnly = true, ScrollBars = ScrollBars.Both, WordWrap = false, Visible = false, BackColor = SystemColors.Window };
    readonly LinkLabel about = new() { AutoSize = true, Anchor = AnchorStyles.Right, Margin = new Padding(3, 6, 3, 6) };
    Updater.Setup? newer;
    readonly Button setup, refresh, open, check, update, resolve, cancel;

    public MainForm()
    {
        Ui.Setup(this, "Обновление 1С", new Size(820, 560));
        StartPosition = FormStartPosition.CenterScreen;

        setup = Ui.Button("Настройки…", async (_, _) => await OpenSettings());
        refresh = Ui.Button("Обновить список", async (_, _) => await LoadReleases());
        open = Ui.Button("Файлы с диска…", (_, _) => PickFiles());
        check = Ui.Button("Проверить", async (_, _) => await Check());
        update = Ui.Button("Обновить…", async (_, _) => await UpdateBase());
        resolve = Ui.Button("База проверена…", async (_, _) => await Resolve());
        resolve.Visible = false;
        cancel = Ui.Button("Отмена", (_, _) => running?.Cancel());
        cancel.Enabled = false;
        about.LinkClicked += (_, _) => OpenAbout();
        ShowNewer(null);
        release.SelectedIndexChanged += (_, _) => Forget();

        var top = new TableLayoutPanel { Dock = DockStyle.Fill, AutoSize = true, ColumnCount = 4 };
        top.ColumnStyles.Add(new ColumnStyle());
        top.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        top.ColumnStyles.Add(new ColumnStyle());
        top.ColumnStyles.Add(new ColumnStyle());
        top.Controls.Add(Ui.Label("База:"), 0, 0);
        top.Controls.Add(target, 1, 0);
        top.Controls.Add(setup, 2, 0);
        top.Controls.Add(about, 3, 0);
        top.Controls.Add(Ui.Label("Релиз:"), 0, 1);
        top.Controls.Add(release, 1, 1);
        top.Controls.Add(refresh, 2, 1);
        top.Controls.Add(open, 3, 1);

        items.Columns.Add("Расширение", 240);
        items.Columns.Add("В базе", 110);
        items.Columns.Add("В релизе", 110);
        items.Columns.Add("Отличий", 80);
        items.Columns.Add("Структура БД", 220);
        items.CheckBoxes = true;
        items.SelectedIndexChanged += (_, _) => ShowDetails();
        items.ItemChecked += (_, e) => Remember(e.Item);
        var split = new SplitContainer { Dock = DockStyle.Fill, Orientation = Orientation.Horizontal, Size = new Size(780, 360), SplitterDistance = 110 };
        split.Panel1.Controls.Add(items);
        split.Panel2.Controls.Add(details);
        split.Panel2.Controls.Add(log);

        var bottom = new TableLayoutPanel { Dock = DockStyle.Fill, AutoSize = true, ColumnCount = 6 };
        bottom.ColumnStyles.Add(new ColumnStyle());
        bottom.ColumnStyles.Add(new ColumnStyle());
        bottom.ColumnStyles.Add(new ColumnStyle());
        bottom.ColumnStyles.Add(new ColumnStyle());
        bottom.ColumnStyles.Add(new ColumnStyle(SizeType.Percent, 100));
        bottom.ColumnStyles.Add(new ColumnStyle());
        bottom.Controls.Add(check, 0, 0);
        bottom.Controls.Add(update, 1, 0);
        bottom.Controls.Add(resolve, 2, 0);
        bottom.Controls.Add(cancel, 3, 0);
        bottom.Controls.Add(status, 4, 0);
        bottom.Controls.Add(bar, 5, 0);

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
        FormClosing += (_, e) =>
        {
            if (updating && MessageBox.Show(this, "Обновление базы продолжится и без окна. Чтобы увидеть его ход, откройте программу снова.\n\nЗакрыть окно?",
                Text, MessageBoxButtons.YesNo, MessageBoxIcon.Information, MessageBoxDefaultButton.Button2) != DialogResult.Yes) e.Cancel = true;
        };
        FormClosed += (_, _) =>
        {
            running?.Cancel();
            if (!updating) DropPlan(); // начатое обновление может ещё копировать файлы
        };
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
        if (settings.CheckUpdates) _ = FindNewer();
        if (!settings.BaseReady) await OpenSettings();
        else await Open();
    }

    /// <summary>Проверка при запуске не мешает работе: без связи с GitHub она молчит, причину покажет «О программе».</summary>
    async Task FindNewer()
    {
        try
        {
            var found = await Updater.Find(default);
            if (!IsDisposed) ShowNewer(found);
        }
        catch (Exception e) when (e is UserError or IOException or ArgumentException or InvalidOperationException) { }
    }

    void ShowNewer(Updater.Setup? found)
    {
        newer = found;
        about.Text = found == null ? "О программе" : $"Доступна версия {found.Version}";
    }

    void OpenAbout()
    {
        using var f = new AboutForm(settings, newer);
        var started = f.ShowDialog(this) == DialogResult.OK;
        if (f.Found != null) ShowNewer(f.Found);
        if (started) Close();
    }

    async Task Open()
    {
        if (settings.GitLabReady) await LoadReleases();
        if (settings.BaseReady) await ShowLast();
    }

    void ShowTarget() => target.Text = !settings.BaseReady
        ? "не выбрана — откройте настройки"
        : $@"{settings.Server}\{settings.Base}" + (settings.User == "" ? "" : $", пользователь {settings.User}");

    async Task OpenSettings()
    {
        bool runner;
        using (var f = new SettingsForm(settings))
        {
            if (f.ShowDialog(this) != DialogResult.OK) return;
            runner = f.Runner;
        }
        ShowTarget();
        Forget();
        await Open();
        if (runner) await SetUpRunner();
    }

    async Task SetUpRunner() => await Busy("Готовлю настройки раннера…", async stop =>
    {
        string blocked = "", unknown = "";
        if (!Runner.StateShared)
        {
            // Каталог состояния сменится, и незаконченное обновление потерялось бы из виду.
            try
            {
                if (await V8Tool.Status(settings, stop) is { } last && (last.running || last.needs_human))
                    blocked = "Обновление базы идёт или прервано. Сохранить настройки можно, когда оно закончится и база будет проверена.";
            }
            catch (UserError e) { blocked = "Не удалось узнать, закончено ли прошлое обновление базы: " + e.Message; }
        }
        var names = new List<string>();
        IReadOnlyList<string> files = new string[0];
        var work = V8Tool.NewDir();
        try
        {
            try
            {
                files = await Files(work, stop);
                foreach (var f in files) names.Add((await V8Tool.Info(f, stop)).name);
            }
            catch (Exception e) when (e is UserError or IOException) { unknown = e.Message; }
            cancel.Enabled = false;
            bar.Style = ProgressBarStyle.Marquee;
            status.Text = "Настройки раннера открыты в отдельном окне";
            var saved = await Task.Run(() => Runner.Open(settings, names, files, unknown, blocked));
            status.Text = saved ? "Настройки раннера сохранены" : "";
        }
        finally { V8Tool.Delete(work); }
    });

    /// <summary>Файлы выбранного релиза, скачанные в work, или файлы с диска.</summary>
    async Task<IReadOnlyList<string>> Files(string work, CancellationToken stop)
    {
        if (release.SelectedItem is not GitLab.Release chosen) return local ?? throw new UserError("Релиз не выбран.");
        status.Text = "Скачиваю релиз…";
        bar.Style = ProgressBarStyle.Continuous;
        return await new GitLab(settings.GitLabUrl, settings.Project, settings.Token)
            .Download(chosen, work, new Progress<int>(p => bar.Value = Math.Min(p, 100)), stop);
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
        if (release.SelectedItem is not GitLab.Release && local == null)
        {
            Ui.Error(this, new UserError("Выберите релиз или файлы с диска."));
            return;
        }
        Forget();
        await Busy("", async stop =>
        {
            var work = V8Tool.NewDir();
            try
            {
                var files = await Files(work, stop);
                bar.Style = ProgressBarStyle.Marquee;
                status.Text = "Сравниваю с базой. Сама база не меняется";
                plan = await V8Tool.MakePlan(settings, files, work, stop);
                ShowPlan(plan.Plan);
                status.Text = "Проверено в " + DateTime.Now.ToString("HH:mm");
            }
            finally
            {
                if (plan == null) V8Tool.Delete(work);
            }
        });
    }

    /// <summary>Отмеченные расширения, которые отличаются от базы.</summary>
    List<V8Tool.Item> Chosen() =>
        items.CheckedItems.Cast<ListViewItem>().Select(x => (V8Tool.Item)x.Tag).Where(i => !i.Same).ToList();

    async Task UpdateBase()
    {
        var chosen = Chosen();
        if (plan is not { } p || chosen.Count == 0) return;
        V8Tool.Way way;
        using (var f = new UpdateForm(settings, p.Plan.@base, chosen))
        {
            if (f.ShowDialog(this) != DialogResult.OK) return;
            way = f.Way;
        }
        V8Tool.State? before = null;
        await Watch(async () =>
        {
            before = await V8Tool.Status(settings, default);
            return await V8Tool.Deploy(settings, p, chosen, way, Line);
        }, () => before?.id);
    }

    /// <summary>Показывает ход обновления и его итог.</summary>
    async Task Watch(Func<Task<int>> work, Func<string?>? previous = null)
    {
        updating = true;
        try
        {
            await Busy("Обновляю базу…", async _ =>
            {
                log.Clear();
                log.Visible = true;
                details.Visible = false;
                Say("Идёт обновление. Прервать его нельзя, а окно можно закрыть: обновление продолжится.", SystemColors.Info, SystemColors.InfoText);
                var code = await work();
                DropPlan();
                items.Items.Clear();
                status.Text = "";
                var last = await V8Tool.Status(settings, default);
                // Отказ до начала обновления: состояние осталось от прошлого раза.
                if (last != null && !last.needs_human && last.id == previous?.Invoke()) last = null;
                ShowResult(code, last);
            });
        }
        finally { updating = false; }
    }

    void Line(string s)
    {
        if (IsDisposed) return;
        log.AppendText(s + Environment.NewLine);
        if (s.StartsWith("[") && s.Contains("] ")) status.Text = s.Substring(s.IndexOf("] ") + 2) + "…";
    }

    void ShowResult(int code, V8Tool.State? s)
    {
        resolve.Visible = s?.needs_human == true;
        var done = s == null || s.installed.Count == 0 ? "" : " Успели обновиться: " + string.Join(", ", s.installed) + ".";
        var copy = s?.backup == null ? "" : " Копия: " + s.backup;
        if (code == 0) Say("База обновлена." + copy, GoodBack, GoodFore);
        else if (resolve.Visible) NeedsHuman(code);
        else if (code == 6) Say("База обновлена, но завершающие действия не выполнены: причина в журнале ниже." + copy, WarnBack, WarnFore);
        else Say((done == "" ? "Обновление не прошло, база не изменилась." : "Обновление не завершено." + done) + " Причина в журнале ниже.", BadBack, BadFore);
    }

    void NeedsHuman(int? code) => Say(
        code == 6 ? "База обновлена, но вход пользователям не возвращён. Причина в журнале ниже; затем нажмите «База проверена»."
            : "Обновление прервалось, состояние базы неизвестно. Вход пользователям может быть закрыт. Проверьте базу в Конфигураторе, затем нажмите «База проверена».",
        BadBack, BadFore);

    /// <summary>Обновление могло начаться в прошлом окне: подключается к нему или напоминает о сбое.</summary>
    async Task ShowLast()
    {
        V8Tool.State? last = null;
        await Busy("", async stop => last = await V8Tool.Status(settings, stop));
        resolve.Visible = last is { needs_human: true };
        if (last == null) return;
        if (last.running) await Watch(() => V8Tool.Follow(settings, Line));
        else if (last.needs_human)
        {
            NeedsHuman(last.code);
            log.Text = $"Обновление {last.id}, шаг «{last.step}»\r\n{last.error?.Replace("\n", "\r\n")}\r\nПрежние конфигурации: {last.run_dir}";
            log.Visible = true;
            details.Visible = false;
        }
    }

    async Task Resolve()
    {
        if (MessageBox.Show(this, $"Вы проверили базу {settings.Server}\\{settings.Base}, и она работает?\n\nВход пользователям и регламентные задания станут такими, какими были до обновления.",
            Text, MessageBoxButtons.YesNo, MessageBoxIcon.Warning, MessageBoxDefaultButton.Button2) != DialogResult.Yes) return;
        await Busy("Возвращаю вход пользователям…", async _ =>
        {
            await V8Tool.Resolve(settings);
            resolve.Visible = false;
            Forget();
            status.Text = "Готово";
        });
    }

    async Task Busy(string text, Func<CancellationToken, Task> work)
    {
        if (running != null) return;
        var controls = new Control[] { setup, about, refresh, open, check, release, resolve, items };
        foreach (var c in controls) c.Enabled = false;
        update.Enabled = false;
        cancel.Enabled = !updating;
        bar.Visible = true;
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
                update.Enabled = plan != null && Chosen().Count > 0;
            }
        }
    }

    /// <summary>План относится к одной базе и одному релизу: при смене любого из них он больше не показывается.</summary>
    void Forget()
    {
        DropPlan();
        items.Items.Clear();
        details.Nodes.Clear();
        log.Visible = false;
        details.Visible = true;
        update.Enabled = false;
        Say("Нажмите «Проверить», чтобы увидеть, что изменится в базе. Сама база при этом не меняется.", SystemColors.Info, SystemColors.InfoText);
    }

    void DropPlan()
    {
        if (plan != null) V8Tool.Delete(plan.Dir);
        plan = null;
    }

    void Say(string text, Color back, Color fore)
    {
        verdict.Text = text;
        verdict.BackColor = back;
        verdict.ForeColor = fore;
    }

    void ShowPlan(V8Tool.Plan p)
    {
        filling = true;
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
            }) { Tag = i, Checked = !i.Same && !settings.Skipped.Contains(SkipKey(i)) });
        }
        filling = false;
        var first = items.Items.Cast<ListViewItem>().OrderByDescending(x => x.Checked).FirstOrDefault();
        if (first != null) first.Selected = true;
        ShowVerdict();
    }

    string SkipKey(V8Tool.Item i) => $@"{settings.Server}\{settings.Base}|{i.name}";

    /// <summary>Снятая галочка запоминается: ненужное расширение не придётся исключать каждый раз.</summary>
    void Remember(ListViewItem row)
    {
        if (filling || row.Tag is not V8Tool.Item i) return;
        settings.Skipped.Remove(SkipKey(i));
        if (!row.Checked && !i.Same) settings.Skipped.Add(SkipKey(i));
        try { settings.Save(); }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { Ui.Error(this, e); }
        ShowVerdict();
    }

    void ShowVerdict()
    {
        if (plan == null) return;
        var chosen = Chosen();
        var lost = chosen.Sum(i => i.lost.Count);
        if (plan.Plan.items.All(i => i.Same)) Say("База уже обновлена: отличий нет.", GoodBack, GoodFore);
        else if (chosen.Count == 0) Say("Отметьте расширения, которые нужно обновить.", SystemColors.Info, SystemColors.InfoText);
        else if (lost > 0) Say($"Пропадут данные: {lost}. Посмотрите список ниже и убедитесь, что они не нужны.", BadBack, BadFore);
        else if (chosen.Any(i => i.structural.Count > 0)) Say("Может измениться структура базы. Удаляемых данных не найдено, но сужение типа реквизита так не распознать.", WarnBack, WarnFore);
        else Say("Есть отличия, структура базы не меняется: можно обновить без остановки работы.", GoodBack, GoodFore);
        update.Enabled = running == null && chosen.Count > 0;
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
