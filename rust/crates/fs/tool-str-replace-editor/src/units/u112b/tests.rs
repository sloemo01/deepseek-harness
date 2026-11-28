use super::*;
use dsh_fs_fs_local::LocalFileSystem;

#[tokio::test]
async fn edits_and_restores_versions_without_clobbering_external_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("edit.txt");
    let fs = LocalFileSystem::new(dir.path(), 4096).unwrap();
    let tool = Editor::new(Arc::new(fs));
    let context = ToolContext {
        cwd: dir.path().into(),
        cancellation: Default::default(),
    };
    let run = |mut input: Value| {
        input["path"] = json!(path);
        tool.execute(input, &context)
    };
    let display = path.display();
    assert_eq!(
        run(json!({"command":"undo_edit"}))
            .await
            .unwrap_err()
            .message,
        format!("No edit history found for {display}.")
    );
    assert_eq!(
        run(json!({"command":"create", "file_text":"cat\ncat\n"}))
            .await
            .unwrap(),
        format!("New file created successfully at: {display}")
    );
    let error = run(json!({"command":"str_replace", "old_str":"cat"}))
        .await
        .unwrap_err();
    assert_eq!(error.code, "FS_AMBIGUOUS_EDIT");
    assert_eq!(
        error.message,
        "No replacement was performed. Multiple occurrences of old_str `cat` in lines [1, 2]. Please ensure it is unique"
    );
    assert_eq!(
        run(json!({"command":"create", "file_text":""}))
            .await
            .unwrap_err()
            .code,
        "FS_ALREADY_EXISTS"
    );
    run(json!({"command":"str_replace", "old_str":"cat\ncat","new_str":"dog"}))
        .await
        .unwrap();
    run(json!({"command":"insert","insert_line":0,"new_str":"first"}))
        .await
        .unwrap();
    let view = run(json!({"command":"view","view_range":[2,-1]}))
        .await
        .unwrap();
    assert!(view.as_str().unwrap().ends_with("     2  dog\n     3  \n"));
    run(json!({"command":"undo_edit"})).await.unwrap();
    run(json!({"command":"undo_edit"})).await.unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "cat\ncat\n");
    run(json!({"command":"insert","insert_line":0,"new_str":"later"}))
        .await
        .unwrap();
    std::fs::write(&path, "external").unwrap();
    assert_eq!(
        run(json!({"command":"undo_edit"})).await.unwrap_err().code,
        "FS_STALE_VERSION"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external");
}

#[tokio::test]
async fn views_empty_files_and_lists_visible_entries_two_levels_deep() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let tool = Editor::new(Arc::new(LocalFileSystem::new(root, 4096).unwrap()));
    let context = ToolContext {
        cwd: root.into(),
        cancellation: Default::default(),
    };
    let empty = root.join("empty");
    std::fs::write(&empty, "").unwrap();
    std::fs::create_dir_all(root.join("visible/nested")).unwrap();
    std::fs::write(root.join("visible/nested/too_deep"), "").unwrap();
    std::fs::write(root.join(".hidden"), "").unwrap();
    let view = tool
        .execute(
            json!({"command":"view","path":empty,"view_range":null}),
            &context,
        )
        .await
        .unwrap();
    assert!(view.as_str().unwrap().ends_with("     1  \n"));
    let directory = tool
        .execute(json!({"command":"view","path":root}), &context)
        .await
        .unwrap();
    let directory = directory.as_str().unwrap();
    assert!(directory.contains(&root.join("visible/nested").to_string_lossy().into_owned()));
    assert!(!directory.contains("too_deep"));
    assert!(!directory.contains(".hidden"));
    let error = tool
        .execute(
            json!({"command":"view","path":root,"view_range":[1,2]}),
            &context,
        )
        .await
        .unwrap_err();
    assert_eq!(
        error.message,
        "The `view_range` parameter is not allowed when `path` points to a directory."
    );
}
