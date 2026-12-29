using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text;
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
        public List<string> Names = new();

        public string Target => $@"{Server}\{Base}";
        public string Encode() => Convert.ToBase64String(Encoding.UTF8.GetBytes(new JavaScriptSerializer().Serialize(this)));
        public static Request Decode(string s) => new JavaScriptSerializer().Deserialize<Request>(Encoding.UTF8.GetString(Convert.FromBase64String(s)));
    }

    /// <summary>Каталог постоянный: на него ссылается конвейер.</summary>
    public static string Home => Path.Combine(Path.GetPathRoot(Environment.SystemDirectory)!, "v8tool");
    public static string Config => Path.Combine(Home, "v8tool.yml");

    /// <summary>Открывает окно настройки с правами администратора и ждёт его закрытия. false — пользователь передумал.</summary>
    public static bool Open(Settings s, IEnumerable<string> names)
    {
        using var me = WindowsIdentity.GetCurrent();
        var r = new Request
        {
            Server = s.Server, Base = s.Base, User = s.User, Platform = s.Platform, CopyFolder = s.CopyFolder,
            Sid = me.User!.Value, Names = names.ToList(),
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
        Environment.SetEnvironmentVariable(StateVariable, Environment.GetEnvironmentVariable(StateVariable, EnvironmentVariableTarget.Machine));
        return true;
    }

    /// <summary>Учётная запись установленной службы GitLab Runner или пустая строка.</summary>
    public static string Account()
    {
        using var key = Registry.LocalMachine.OpenSubKey(@"SYSTEM\CurrentControlSet\Services\gitlab-runner");
        return key?.GetValue("ObjectName") as string ?? "";
    }

    /// <summary>Повторный запуск безопасен: прежние настройки сохраняются рядом, права назначаются заново.</summary>
    public static void Apply(Request r, string account, string copies)
    {
        var runner = Find(account);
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
        var state = Environment.GetEnvironmentVariable(StateVariable, EnvironmentVariableTarget.Machine);
        var known = !string.IsNullOrEmpty(state);
        if (!known) state = Path.Combine(Home, "state");
        Allow(state!, runner, user);
        Allow(copies, runner);

        var text = Yaml(r, copies);
        if (File.Exists(Config) && File.ReadAllText(Config) != text)
            File.Move(Config, $"{Config}.{DateTime.Now:yyyyMMdd-HHmmss}.old");
        File.WriteAllText(Config, text);
        if (!Allowed.Contains(r.Target)) Allowed.Add(r.Target);
        if (!known) Environment.SetEnvironmentVariable(StateVariable, state, EnvironmentVariableTarget.Machine);
    }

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

    static string Yaml(Request r, string copies)
    {
        var p = Platform.At(r.Platform);
        var lines = new List<string>
        {
            "# Обновление базы раннером GitLab. Создано кнопкой «Настроить раннер». Паролей здесь нет.",
            "# Все настройки: https://github.com/merkulovalexey/onec-tools/blob/main/docs/DEPLOY.md",
            "platform:",
            "  designer: " + Quote(p.Designer),
            "  rac: " + Quote(p.Rac),
            "targets:",
            $"  {Quote(r.Base)}:",
            $"    connection: {{ server: {Quote(r.Server)}, base: {Quote(r.Base)} }}",
        };
        if (r.User != "") lines.Add("    user: " + Quote(r.User));
        lines.Add("    files: # порядок установки");
        lines.AddRange(r.Names.Select(n => "      - " + Quote(n)));
        lines.Add("    restructure: ask # изменение структуры базы — только с согласия");
        lines.Add($"    backup: {{ dt: {Quote(copies)} }} # перед изменением структуры");
        lines.Add($"    sessions: {{ agent: {Quote(p.AgentOf(r.Server))}, open: fail }} # terminate — завершать открытые сеансы");
        return string.Join("\r\n", lines) + "\r\n";
    }

    static string Quote(string s) => "'" + s.Replace("'", "''") + "'";
}
