use super::*;
use dsh_fs_fs_local::LocalFileSystem;

struct Fixture {
    root: PathBuf,
    tool: Editor,
    context: ToolContext,
    _dir: tempfile::TempDir,
}

fn fixture(limit: usize) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let fs = LocalFileSystem::new(&root, 4096).unwrap();
    let mut tool = Editor::new(Arc::new(fs));
    if limit != 16_000 {
        tool = tool
            .with_options(
                NonZeroUsize::new(limit).unwrap(),
                presentation::DESCRIPTION.into(),
            )
            .unwrap();
    }
    let context = ToolContext {
        cwd: root.clone(),
        cancellation: Default::default(),
    };
    Fixture {
        root,
        tool,
        context,
        _dir: dir,
    }
}

impl Fixture {
    async fn run(&self, input: Value) -> Result<Value, ToolError> {
        self.tool.execute(input, &self.context).await
    }

    fn join(&self, name: &str) -> String {
        self.root.join(name).display().to_string()
    }
}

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

#[tokio::test]
async fn canonical_view_output_and_insert_positions() {
    let fixture = fixture(16_000);
    let sample = fixture.join("sample.txt");
    assert_eq!(
        fixture
            .run(json!({"command":"create","path":sample,"file_text":"one\ntwo\nthree\n"}))
            .await
            .unwrap(),
        format!("New file created successfully at: {sample}")
    );
    let view = fixture
        .run(json!({"command":"view","path":sample,"view_range":[2,-1]}))
        .await
        .unwrap();
    assert_eq!(
        view.as_str().unwrap(),
        format!(
            "Here's the content of {sample} with line numbers (which has a total of 4 lines) with view_range=[2, -1]:\n     2  two\n     3  three\n     4  \n"
        )
    );
    assert_eq!(
        fixture
            .run(json!({"command":"str_replace","path":sample,"old_str":"two","new_str":"TWO"}))
            .await
            .unwrap(),
        format!("The file {sample} has been edited successfully.")
    );
    assert_eq!(
        fixture
            .run(json!({"command":"str_replace","path":sample,"old_str":"TWO"}))
            .await
            .unwrap(),
        format!("The file {sample} has been edited successfully.")
    );
    fixture
        .run(json!({"command":"insert","path":sample,"insert_line":1,"new_str":"between"}))
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(&sample).unwrap(),
        "one\nbetween\n\nthree\n"
    );

    let plain = fixture.join("plain.txt");
    std::fs::write(&plain, "one\ntwo").unwrap();
    fixture
        .run(json!({"command":"insert","path":plain,"insert_line":2,"new_str":"three"}))
        .await
        .unwrap();
    assert_eq!(std::fs::read_to_string(&plain).unwrap(), "one\ntwo\nthree");

    let newline = fixture.join("newline.txt");
    std::fs::write(&newline, "one\n").unwrap();
    fixture
        .run(json!({"command":"insert","path":newline,"insert_line":2,"new_str":"three"}))
        .await
        .unwrap();
    assert_eq!(std::fs::read_to_string(&newline).unwrap(), "one\n\nthree");
}

#[tokio::test]
async fn argument_and_state_errors_match_oracle() {
    let fixture = fixture(16_000);
    let ambiguous = fixture.join("ambiguous.txt");
    let empty = fixture.join("empty.txt");
    let three = fixture.join("three-lines.txt");
    let directory = fixture.join("directory");
    std::fs::write(&ambiguous, "same same").unwrap();
    std::fs::write(&empty, "").unwrap();
    std::fs::write(&three, "one\ntwo\nthree").unwrap();
    std::fs::create_dir(&directory).unwrap();

    let args_cases = [
        json!({"command":"view","path":""}),
        json!({"command":"view","path":ambiguous,"view_range":[1]}),
        json!({"command":"view","path":ambiguous,"view_range":[0,1]}),
        json!({"command":"view","path":ambiguous,"view_range":[1.5,2]}),
        json!({"command":"view","path":three,"view_range":[1,99]}),
        json!({"command":"view","path":three,"view_range":[2,1]}),
        json!({"command":"view","path":directory,"view_range":[1,1]}),
        json!({"command":"create","path":fixture.join("new.txt")}),
        json!({"command":"create","path":fixture.join("new.txt"),"file_text":null}),
        json!({"command":"str_replace","path":ambiguous,"new_str":"x"}),
        json!({"command":"str_replace","path":ambiguous,"old_str":null,"new_str":"x"}),
        json!({"command":"str_replace","path":ambiguous,"old_str":"same same","new_str":null}),
        json!({"command":"str_replace","path":ambiguous,"old_str":"","new_str":"x"}),
        json!({"command":"insert","path":ambiguous,"new_str":"x"}),
        json!({"command":"insert","path":ambiguous,"insert_line":null,"new_str":"x"}),
        json!({"command":"insert","path":ambiguous,"insert_line":0,"new_str":null}),
        json!({"command":"insert","path":ambiguous,"insert_line":-1,"new_str":"x"}),
        json!({"command":"insert","path":ambiguous,"insert_line":1.5,"new_str":"x"}),
        json!({"command":"insert","path":ambiguous,"insert_line":99,"new_str":"x"}),
        json!({"command":"insert","path":empty,"insert_line":2,"new_str":"x"}),
    ];
    for case in args_cases {
        let error = fixture.run(case.clone()).await.unwrap_err();
        assert_eq!(
            (error.name, error.code),
            ("ToolArgsError", "INVALID_ARGS"),
            "case {case}"
        );
    }
    assert_eq!(std::fs::read_to_string(&ambiguous).unwrap(), "same same");

    let missing = fixture
        .run(json!({"command":"view","path":fixture.join("missing.txt")}))
        .await
        .unwrap_err();
    assert_eq!((missing.name, missing.code), ("FsError", "FS_NOT_FOUND"));
    assert_eq!(
        missing.message,
        format!(
            "The path {} does not exist. Please provide a valid path.",
            fixture.join("missing.txt")
        )
    );

    let exists = fixture
        .run(json!({"command":"create","path":ambiguous,"file_text":"overwrite"}))
        .await
        .unwrap_err();
    assert_eq!(exists.code, "FS_ALREADY_EXISTS");

    let into_dir = fixture
        .run(json!({"command":"insert","path":directory,"insert_line":0,"new_str":"x"}))
        .await
        .unwrap_err();
    assert_eq!(into_dir.code, "FS_NOT_REGULAR_FILE");
    assert_eq!(
        into_dir.message,
        format!(
            "The path {directory} is a directory and only the `view` command can be used on directories"
        )
    );

    let relative = fixture
        .run(json!({"command":"view","path":"ambiguous.txt"}))
        .await
        .unwrap_err();
    assert_eq!(relative.code, "INVALID_ARGS");
    assert!(relative.message.contains("is not an absolute path"));

    let verbatim = fixture
        .run(json!({"command":"str_replace","path":ambiguous,"old_str":"absent","new_str":"x"}))
        .await
        .unwrap_err();
    assert_eq!(verbatim.code, "FS_EDIT_NOT_FOUND");
    assert!(verbatim.message.contains(&format!(
        "old_str `absent` did not appear verbatim in {ambiguous}"
    )));
}

#[tokio::test]
async fn writes_replacement_text_literally_and_counts_multiline_match_lines() {
    let fixture = fixture(16_000);
    let literal = fixture.join("literal.txt");
    std::fs::write(&literal, "before OLD after").unwrap();
    let replacement = "$&|$`|$'|$$";
    fixture
        .run(json!({"command":"str_replace","path":literal,"old_str":"OLD","new_str":replacement}))
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(&literal).unwrap(),
        format!("before {replacement} after")
    );

    let multi = fixture.join("multi.txt");
    std::fs::write(&multi, "alpha\nbeta\nmiddle\nalpha\nbeta").unwrap();
    let error = fixture
        .run(json!({"command":"str_replace","path":multi,"old_str":"alpha\nbeta","new_str":"x"}))
        .await
        .unwrap_err();
    assert!(
        error
            .message
            .contains("Multiple occurrences of old_str `alpha\nbeta` in lines [1, 4]")
    );

    let mixed = fixture.join("mixed-eol.txt");
    std::fs::write(&mixed, "alpha\r\nbeta\nmiddle\nalpha\nbeta").unwrap();
    fixture
        .run(json!({"command":"str_replace","path":mixed,"old_str":"alpha\r\nbeta","new_str":"replaced"}))
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(&mixed).unwrap(),
        "replaced\nmiddle\nalpha\nbeta"
    );
}

#[tokio::test]
async fn clips_at_code_unit_boundary_without_splitting_surrogate_pair() {
    let outer = tempfile::tempdir().unwrap();
    let root = outer.path().to_path_buf();
    let file = root.join("emoji.txt");
    std::fs::write(&file, format!("{}tail", "😀".repeat(4))).unwrap();

    let wide = Editor::new(Arc::new(LocalFileSystem::new(&root, 4096).unwrap()));
    let context = ToolContext {
        cwd: root.clone(),
        cancellation: Default::default(),
    };
    let untruncated = wide
        .execute(json!({"command":"view","path":file}), &context)
        .await
        .unwrap();
    let untruncated = untruncated.as_str().unwrap();
    let split_at = untruncated.find('😀').unwrap() + '😀'.len_utf16() - 1;
    let clipped = Editor::new(Arc::new(LocalFileSystem::new(&root, 4096).unwrap()))
        .with_options(
            NonZeroUsize::new(split_at).unwrap(),
            presentation::DESCRIPTION.into(),
        )
        .unwrap();
    let rendered = clipped
        .execute(json!({"command":"view","path":file}), &context)
        .await
        .unwrap();
    let rendered = rendered.as_str().unwrap();
    let prefix: String = untruncated.chars().take(split_at - 1).collect();
    assert!(
        rendered.starts_with(&format!("{prefix}<response clipped>")),
        "rendered: {rendered}"
    );
}

#[tokio::test]
async fn present_call_matches_oracle_cards() {
    let card = |input: Value| Editor::present_call(&input).unwrap();
    assert_eq!(
        card(json!({"command":"view","path":"/w/a.txt"})),
        json!({"card":"generic","title":"view /w/a.txt","kind":"read","locations":[{"path":"/w/a.txt"}]})
    );
    assert_eq!(
        card(json!({"command":"create","path":"/w/a.txt","file_text":"hello"})),
        json!({"card":"diff","title":"create /w/a.txt","diffs":[{"path":"/w/a.txt","oldText":null,"newText":"hello"}],"locations":[{"path":"/w/a.txt"}]})
    );
    assert_eq!(
        card(json!({"command":"str_replace","path":"/w/a.txt","old_str":"old","new_str":"new"})),
        json!({"card":"diff","title":"str_replace /w/a.txt","diffs":[{"path":"/w/a.txt","oldText":"old","newText":"new"}],"locations":[{"path":"/w/a.txt"}]})
    );
    assert_eq!(
        card(json!({"command":"str_replace","path":"/w/a.txt"})),
        json!({"card":"diff","title":"str_replace /w/a.txt","diffs":[{"path":"/w/a.txt","oldText":null,"newText":""}],"locations":[{"path":"/w/a.txt"}]})
    );
    assert_eq!(
        card(json!({"command":"insert","path":"/w/a.txt","insert_line":0,"new_str":"x"})),
        json!({"card":"generic","title":"insert /w/a.txt","kind":"edit","locations":[{"path":"/w/a.txt","line":1}]})
    );
    assert_eq!(
        card(json!({"command":"insert","path":"/w/a.txt","insert_line":null,"new_str":"x"})),
        json!({"card":"generic","title":"insert /w/a.txt","kind":"edit","locations":[{"path":"/w/a.txt"}]})
    );
}
