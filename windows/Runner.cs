using System;
using System.Collections;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Security.AccessControl;
using System.Security.Principal;
using System.ServiceProcess;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading.Tasks;
using System.Web.Script.Serialization;
using Microsoft.Win32;

namespace V8ToolUi;

/// <summary>Готовит машину к обновлению базы раннером GitLab: настройки в постоянном месте, права и общее состояние.</summary>
/// <remarks>Нужны права администратора, поэтому окно настройки открывает вторая копия программы.</remarks>
static class Runner
{
    const string StateVariable = "V8TOOL_STATE";

    /// <summary>То, что вторая копия не узнает сама: она может работать от имени другого администратора. Паролей здесь нет.</summary>
    public sealed class Request
    {
        public string Server = "", Base = "", User = "", Platform = "", CopyFolder = "";
        /// <summary>Кто нажал кнопку: его окну нужен доступ к общему состоянию.</summary>
        public string Sid = "";
        /// <summary>Расширения из релиза. Если узнать их не удалось, причина в Unknown.</summary>
        public List<string> Names = new();
        public string Unknown = "";
        /// <summary>Файлы релиза для проверки от имени раннера.</summary>
        public List<string> Files = new();
        /// <summary>Почему сейчас нельзя сохранять; пусто — можно.</summary>
        public string Blocked = "";

        public string Target => $@"{Server}\{Base}";
        public string Encode() => Convert.ToBase64String(Encoding.UTF8.GetBytes(new JavaScriptSerializer().Serialize(this)));
        public static Request Decode(string s) => new JavaScriptSerializer().Deserialize<Request>(Encoding.UTF8.GetString(Convert.FromBase64String(s)));
    }

    /// <summary>Каталог постоянный: на него ссылается конвейер.</summary>
    public static string Home => Path.Combine(Path.GetPathRoot(Environment.SystemDirectory)!, "v8tool");
    public static string Config => Path.Combine(Home, "v8tool.yml");

    public static string? State => Environment.GetEnvironmentVariable(StateVariable, EnvironmentVariableTarget.Machine);

    /// <summary>У окна и раннера уже общий каталог состояния.</summary>
    public static bool StateShared => !string.IsNullOrEmpty(State);

    /// <summary>Открывает окно настройки с правами администратора и ждёт его закрытия. false — пользователь передумал.</summary>
    public static bool Open(Settings s, IEnumerable<string> names, IEnumerable<string> files, string unknown, string blocked)
    {
        using var me = WindowsIdentity.GetCurrent();
        var r = new Request
        {
            Server = s.Server, Base = s.Base, User = s.User, Platform = s.Platform, CopyFolder = s.CopyFolder,
            Sid = me.User!.Value, Names = names.ToList(), Files = files.ToList(), Unknown = unknown, Blocked = blocked,
        };
        try
        {
            var info = new ProcessStartInfo(typeof(Runner).Assembly.Location, V8Tool.Join(new[] { "--runner", r.Encode() })) { UseShellExecute = true, Verb = "runas" };
            using var p = Process.Start(info);
            p.WaitForExit();
            if (p.ExitCode != 0) return false;
        }
        catch (Win32Exception e) when (e.NativeErrorCode == 1223) { return false; }
        // Это окно запущено раньше, чем появилась переменная.
        Environment.SetEnvironmentVariable(StateVariable, State);
        return true;
    }

    /// <summary>Учётная запись установленной службы GitLab Runner или пустая строка.</summary>
    public static string Account()
    {
        using var key = Registry.LocalMachine.OpenSubKey(@"SYSTEM\CurrentControlSet\Services\gitlab-runner");
        return key?.GetValue("ObjectName") as string ?? "";
    }

    /// <summary>Кому выданы права при прошлой настройке, если службы ещё нет.</summary>
    public static string Granted()
    {
        if (!File.Exists(Config)) return "";
        var own = new[] { WellKnownSidType.BuiltinAdministratorsSid, WellKnownSidType.LocalSystemSid }.Select(t => new SecurityIdentifier(t, null)).ToList();
        var rule = Directory.GetAccessControl(Home, AccessControlSections.Access).GetAccessRules(true, false, typeof(SecurityIdentifier))
            .Cast<FileSystemAccessRule>().FirstOrDefault(x => x.AccessControlType == AccessControlType.Allow && !own.Contains(x.IdentityReference));
        try { return rule?.IdentityReference.Translate(typeof(NTAccount)).Value ?? ""; }
        catch (IdentityNotMappedException) { return ""; } // учётную запись удалили
    }

    /// <summary>Состояние службы для показа.</summary>
    public static string Service()
    {
        try
        {
            using var s = new ServiceController("gitlab-runner");
            return s.Status == ServiceControllerStatus.Running ? "работает" : "остановлена";
        }
        catch (InvalidOperationException) { return "не установлена"; }
    }

    /// <summary>Настройки в файле и часть, которая относится к базе из запроса.</summary>
    public sealed class Current
    {
        public Dictionary<string, object> Root = new();
        /// <summary>Имя базы в файле. Target == null — для неё настроек ещё нет.</summary>
        public string Key = "";
        public Dictionary<string, object>? Target;
        public List<string> Others = new();
        public DateTime? Changed;
        public string Error = "";
        /// <summary>Выбранное ещё не записано: прошлая попытка могла сорваться на полпути.</summary>
        public bool Unsaved;

        public string Bin => Text(Part(Root, "platform"), "designer") is { Length: > 0 } designer ? Path.GetDirectoryName(designer) ?? "" : "";
        public string User => Text(Target, "user");
        public string[] Names => (Target != null && Target.TryGetValue("files", out var f) ? f as IEnumerable : null)?.Cast<object>().Select(x => $"{x}").ToArray() ?? new string[0];
        public string Copies => Text(Part(Target, "backup"), "dt");
        /// <summary>Копию делает своя команда: окно её не меняет.</summary>
        public string CopyCommand => Text(Part(Target, "backup"), "command");
        public bool Terminate => Text(Part(Target, "sessions"), "open") == "terminate";
        public string ClusterUser => Text(Part(Target, "sessions"), "cluster_user");
        public string PasswordVariable => Text(Target, "password_env");
        /// <summary>Настройки есть, а управления сеансами в них нет: так решил тот, кто правил файл.</summary>
        public bool NoSessions => Target != null && Part(Target, "sessions") == null;
    }

    static Dictionary<string, object>? Part(Dictionary<string, object>? d, string key) =>
        d != null && d.TryGetValue(key, out var v) ? v as Dictionary<string, object> : null;

    static string Text(Dictionary<string, object>? d, string key) => d != null && d.TryGetValue(key, out var v) ? v as string ?? "" : "";

    static Dictionary<string, object> Make(Dictionary<string, object> d, string key)
    {
        if (Part(d, key) is { } old) return old;
        var made = new Dictionary<string, object>();
        d[key] = made;
        return made;
    }

    public static Current Load(Request r)
    {
        var c = new Current { Key = r.Base };
        if (!File.Exists(Config)) return c;
        c.Changed = File.GetLastWriteTime(Config);
        try { c.Root = Task.Run(() => V8Tool.Config(Config)).GetAwaiter().GetResult(); }
        catch (UserError e) { c.Error = e.Message; return c; }
        var targets = Part(c.Root, "targets")!;
        bool Same(string key)
        {
            var at = Part(Part(targets, key), "connection");
            return Text(at, "server").Equals(r.Server, StringComparison.OrdinalIgnoreCase) && Text(at, "base").Equals(r.Base, StringComparison.OrdinalIgnoreCase);
        }
        // То же имя с другим сервером — та же база: сервер могли назвать иначе.
        c.Key = targets.Keys.FirstOrDefault(Same) ?? targets.Keys.FirstOrDefault(k => k == r.Base) ?? r.Base;
        c.Target = Part(targets, c.Key);
        c.Others = targets.Keys.Where(k => k != c.Key).ToList();
        return c;
    }

    /// <summary>Выбранное в окне. null — оставить как в файле.</summary>
    public sealed class Choice
    {
        public string Bin = "", User = "", Account = "";
        public string[] Names = new string[0];
        public string? Copies;
        public bool? Terminate;
    }

    /// <summary>Повторный запуск безопасен: прежние настройки сохраняются рядом, права назначаются заново.</summary>
    public static void Apply(Request r, Current c, Choice x)
    {
        var runner = Find(x.Account);
        var user = new SecurityIdentifier(r.Sid);

        // В настройках можно указать команды, которые выполнит раннер. Поэтому менять их могут только администраторы.
        Directory.CreateDirectory(Home);
        var acl = new DirectorySecurity();
        acl.SetAccessRuleProtection(true, false);
        acl.SetOwner(new SecurityIdentifier(WellKnownSidType.BuiltinAdministratorsSid, null));
        acl.AddAccessRule(Rule(new SecurityIdentifier(WellKnownSidType.BuiltinAdministratorsSid, null), FileSystemRights.FullControl));
        acl.AddAccessRule(Rule(new SecurityIdentifier(WellKnownSidType.LocalSystemSid, null), FileSystemRights.FullControl));
        acl.AddAccessRule(Rule(runner, FileSystemRights.ReadAndExecute));
        Directory.SetAccessControl(Home, acl);

        // Уже заданный каталог не меняем: в нём история обновлений.
        var known = StateShared;
        var state = known ? State! : Path.Combine(Home, "state");
        Allow(state, runner, user);
        if (x.Copies != null) Allow(x.Copies, runner);

        var before = Yaml(c.Root);
        Change(r, c, x);
        var after = Yaml(c.Root);
        // Без изменений файл не переписываем: в нём могут быть комментарии.
        c.Unsaved |= c.Changed == null || c.Error != "" || before != after;
        if (c.Unsaved)
        {
            if (File.Exists(Config)) File.Move(Config, $"{Config}.{DateTime.Now:yyyyMMdd-HHmmss}.old");
            File.WriteAllText(Config, Header + after);
            c.Unsaved = false;
        }
        if (!Allowed.Contains(r.Target)) Allowed.Add(r.Target);
        if (!known) Environment.SetEnvironmentVariable(StateVariable, state, EnvironmentVariableTarget.Machine);
    }

    public static bool IsSystem(string account) => Find(account) is var s
        && (s.IsWellKnown(WellKnownSidType.LocalSystemSid) || s.IsWellKnown(WellKnownSidType.LocalServiceSid) || s.IsWellKnown(WellKnownSidType.NetworkServiceSid));

    static SecurityIdentifier Find(string account)
    {
        var name = account.Trim();
        if (name.Equals("LocalSystem", StringComparison.OrdinalIgnoreCase)) return new SecurityIdentifier(WellKnownSidType.LocalSystemSid, null);
        if (name.StartsWith(@".\")) name = Environment.MachineName + name.Substring(1);
        try { return (SecurityIdentifier)new NTAccount(name).Translate(typeof(SecurityIdentifier)); }
        catch (IdentityNotMappedException)
        {
            throw new UserError($"Учётной записи {account} на этом компьютере нет. Создайте её: «Управление компьютером» → «Локальные пользователи и группы» → «Пользователи».");
        }
    }

    static void Allow(string dir, params SecurityIdentifier[] who)
    {
        Directory.CreateDirectory(dir);
        var acl = Directory.GetAccessControl(dir, AccessControlSections.Access);
        foreach (var sid in who) acl.AddAccessRule(Rule(sid, FileSystemRights.Modify));
        Directory.SetAccessControl(dir, acl);
    }

    static FileSystemAccessRule Rule(SecurityIdentifier who, FileSystemRights rights) =>
        new(who, rights, InheritanceFlags.ContainerInherit | InheritanceFlags.ObjectInherit, PropagationFlags.None, AccessControlType.Allow);

    /// <summary>Меняет только то, что есть в окне. Остальное в файле могли дописать вручную.</summary>
    static void Change(Request r, Current c, Choice x)
    {
        var p = Platform.At(x.Bin);
        if (!c.Bin.Equals(x.Bin, StringComparison.OrdinalIgnoreCase))
        {
            var programs = Make(c.Root, "platform");
            programs["designer"] = p.Designer;
            programs["rac"] = p.Rac;
        }
        var t = Make(Make(c.Root, "targets"), c.Key);
        var at = Make(t, "connection");
        at["server"] = r.Server;
        at["base"] = r.Base;
        if (x.User != "") t["user"] = x.User;
        else t.Remove("user");
        t["files"] = x.Names;
        if (!t.ContainsKey("restructure")) t["restructure"] = "ask";
        if (x.Copies != null) Make(t, "backup")["dt"] = x.Copies;
        if (x.Terminate is not { } terminate) return;
        var sessions = Make(t, "sessions");
        if (!sessions.ContainsKey("ras") && !sessions.ContainsKey("agent")) sessions["agent"] = p.AgentOf(r.Server);
        if (terminate || sessions.ContainsKey("open") || c.Target == null) sessions["open"] = terminate ? "terminate" : "fail";
    }

    const string Header = "# Обновление базы раннером GitLab. Записано окном «Настройки раннера». Паролей здесь нет.\r\n"
        + "# Все настройки: https://github.com/merkulovalexey/onec-tools/blob/main/docs/DEPLOY.md\r\n";

    static string Yaml(Dictionary<string, object> root)
    {
        var s = new StringBuilder();
        Write(s, root, "");
        return s.ToString();
    }

    static void Write(StringBuilder s, Dictionary<string, object> map, string indent)
    {
        foreach (var kv in map)
        {
            s.Append(indent).Append(Regex.IsMatch(kv.Key, "^[a-z_]+$") && kv.Key is not ("true" or "false" or "null") ? kv.Key : Scalar(kv.Key)).Append(':');
            if (kv.Value is Dictionary<string, object> { Count: > 0 } inner)
            {
                s.Append("\r\n");
                Write(s, inner, indent + "  ");
            }
            else if (kv.Value is IEnumerable and not string and not Dictionary<string, object>)
            {
                var items = ((IEnumerable)kv.Value).Cast<object>().ToList();
                s.Append(items.Count == 0 ? " []\r\n" : "\r\n");
                foreach (var i in items) s.Append(indent).Append("  - ").Append(Scalar(i)).Append("\r\n");
            }
            else s.Append(' ').Append(Scalar(kv.Value)).Append("\r\n");
        }
    }

    /// <summary>Сложные значения и строки с переносами пишутся в JSON: он допустим в YAML.</summary>
    static string Scalar(object? v) => v is string t && !t.Any(char.IsControl) ? Quote(t) : new JavaScriptSerializer().Serialize(v);

    static string Quote(string s) => "'" + s.Replace("'", "''") + "'";
}
