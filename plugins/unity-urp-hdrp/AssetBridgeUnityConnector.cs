// Asset Bridge - Unity Live Connector (EditorWindow + Inbox Watcher)
// Place inside Assets/Editor/ in your Unity project, then open Window > Asset Bridge Live.
using System;
using System.IO;
using System.Reflection;
using UnityEditor;
using UnityEngine;

public class AssetBridgeUnityConnector : EditorWindow
{
    private static readonly string BridgeHome = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
        ".asset_bridge"
    );
    private static readonly string InboxDir = Path.Combine(BridgeHome, "inbox", "unity");
    private static readonly string StatusFile = Path.Combine(BridgeHome, "status", "unity.json");

    private static bool _autoSync = true;
    private static double _nextPollTime = 0.0;
    private static int _importedTotal = 0;
    private static string _lastAsset = "";
    private static string _lastError = "";

    [MenuItem("Window/Asset Bridge Live")]
    public static void ShowWindow()
    {
        GetWindow<AssetBridgeUnityConnector>("Asset Bridge");
    }

    private void OnEnable()
    {
        EditorApplication.update -= OnEditorUpdate;
        EditorApplication.update += OnEditorUpdate;
    }

    private void OnDisable()
    {
        EditorApplication.update -= OnEditorUpdate;
    }

    private static void OnEditorUpdate()
    {
        if (!_autoSync) return;
        if (EditorApplication.timeSinceStartup < _nextPollTime) return;
        _nextPollTime = EditorApplication.timeSinceStartup + 1.0;
        SyncNow();
    }

    public static int SyncNow()
    {
        if (!Directory.Exists(InboxDir)) return 0;
        string[] files = Directory.GetFiles(InboxDir, "*_unity.cs");
        Array.Sort(files, StringComparer.OrdinalIgnoreCase);
        if (files.Length == 0) return 0;

        string jobFolder = "Assets/Editor/AssetBridgeJobs";
        Directory.CreateDirectory(jobFolder);

        int count = 0;
        foreach (string srcPath in files)
        {
            string fileName = Path.GetFileName(srcPath);
            string dstAssetPath = Path.Combine(jobFolder, fileName).Replace("\\", "/");
            try
            {
                // Remove previous generated job scripts to avoid CS0101 duplicate AssetBridgeImportJob class errors.
                foreach (string oldJob in Directory.GetFiles(jobFolder, "*_unity.cs"))
                {
                    if (!string.Equals(oldJob.Replace("\\", "/"), dstAssetPath, StringComparison.OrdinalIgnoreCase))
                    {
                        File.Delete(oldJob);
                    }
                }
                File.Copy(srcPath, dstAssetPath, true);
                File.Delete(srcPath);
                AssetDatabase.ImportAsset(dstAssetPath, ImportAssetOptions.ForceSynchronousImport);
                ExecuteGeneratedJob();
                _lastAsset = fileName.Replace("_unity.cs", "");
                _lastError = "";
                _importedTotal++;
                count++;
                WriteStatus(_lastAsset, null, _importedTotal);
            }
            catch (Exception ex)
            {
                string failedDir = Path.Combine(InboxDir, "_failed");
                Directory.CreateDirectory(failedDir);
                string failedDst = Path.Combine(failedDir, fileName);
                if (File.Exists(srcPath))
                {
                    if (File.Exists(failedDst)) File.Delete(failedDst);
                    File.Move(srcPath, failedDst);
                }
                _lastError = ex.Message;
                WriteStatus(null, ex.Message, _importedTotal);
                Debug.LogError("[Asset Bridge] Import failed for " + fileName + ": " + ex);
            }
        }
        return count;
    }

    private static void ExecuteGeneratedJob()
    {
        foreach (Assembly asm in AppDomain.CurrentDomain.GetAssemblies())
        {
            Type jobType = asm.GetType("AssetBridgeImportJob");
            if (jobType != null)
            {
                MethodInfo run = jobType.GetMethod("Run", BindingFlags.Public | BindingFlags.Static);
                if (run != null)
                {
                    run.Invoke(null, null);
                    return;
                }
            }
        }
    }

    private static void WriteStatus(string lastAsset, string lastError, int total)
    {
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(StatusFile));
            string json = "{\n"
                + "  \"last_sync\": \"" + DateTime.Now.ToString("yyyy-MM-ddTHH:mm:ss") + "\",\n"
                + "  \"last_asset\": " + (string.IsNullOrEmpty(lastAsset) ? "null" : "\"" + EscapeJson(lastAsset) + "\"") + ",\n"
                + "  \"last_error\": " + (string.IsNullOrEmpty(lastError) ? "null" : "\"" + EscapeJson(lastError) + "\"") + ",\n"
                + "  \"imported_total\": " + total + "\n"
                + "}";
            File.WriteAllText(StatusFile, json);
        }
        catch { }
    }

    private static string EscapeJson(string s)
    {
        return s.Replace("\\", "\\\\").Replace("\"", "\\\"");
    }

    private void OnGUI()
    {
        GUILayout.Label("Asset Bridge Live Connector", EditorStyles.boldLabel);
        _autoSync = EditorGUILayout.Toggle("Auto-Sync (1s)", _autoSync);
        if (GUILayout.Button("Sync Now"))
        {
            int n = SyncNow();
            Debug.Log("[Asset Bridge] Synced " + n + " asset(s).");
        }
        if (!string.IsNullOrEmpty(_lastAsset))
            EditorGUILayout.LabelField("Last Asset", _lastAsset);
        if (!string.IsNullOrEmpty(_lastError))
            EditorGUILayout.HelpBox(_lastError, MessageType.Error);
    }
}
