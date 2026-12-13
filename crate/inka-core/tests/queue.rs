//! Narrowing the review queue and choosing its order (`queue::QueueChoice`),
//! on a project with a namespace, held in memory.

use std::path::Path;

use inka_core::argument::{Argument, load_argument_with};
use inka_core::queue::{QueueChoice, QueueOrder, StateFilter};
use inka_core::records;
use inka_core::review::{self, BlockedItem, PageData};
use inka_core::storage::InMemory;
use inka_core::view::Mode;

const PROJECT: &str = "project";

const MANIFEST: &str = "[project]\nname = \"t\"\nformat = 2\n\n[phases]\norder = [\"M1\"]\ncurrent = \"M1\"\n\n[values]\nfiles = []\n";

/// `root` rests on `power::bus` and `zeta`; `power::bus` on `power::cell`,
/// which its file declares before it. `zeta` carries `#mass`.
fn project() -> InMemory {
    let storage = InMemory::new();
    let root = Path::new(PROJECT);
    storage.put(root.join("inka.toml"), MANIFEST);
    storage.put(
        root.join("argument/top.inka"),
        "objective root {\n    ```\n    the claim\n    ```\n    supporters: power::bus, zeta\n}\n\n\
         fiat zeta #mass {\n    ```\n    given\n    ```\n}\n",
    );
    storage.put(
        root.join("argument/power/eps.inka"),
        "fiat cell {\n    ```\n    a cell\n    ```\n}\n\n\
         structure bus {\n    ```\n    the bus\n    ```\n    supporters: cell\n}\n",
    );
    storage
}

fn loaded(storage: &InMemory) -> (Argument, PageData) {
    let argument = load_argument_with(Path::new(PROJECT), storage).expect("the project loads");
    let store = records::store_dir(Path::new(PROJECT), argument.view.format);
    let page = review::page(
        &argument,
        &store,
        storage,
        Some("carol"),
        inka_core::identity::Issuers::shipped(),
    )
    .expect("the page reads");
    (argument, page)
}

fn listed(choice: &QueueChoice) -> Vec<String> {
    let (argument, page) = loaded(&project());
    choice
        .arrange(&argument.view, &page.queue)
        .items
        .into_iter()
        .map(|item| item.id)
        .collect()
}

fn ordered(order: QueueOrder) -> Vec<String> {
    listed(&QueueChoice::new(Vec::new(), &[], &[], order))
}

#[test]
fn the_default_choice_leaves_the_queue_as_it_is() {
    let (argument, page) = loaded(&project());

    assert_eq!(
        QueueChoice::default().arrange(&argument.view, &page.queue),
        page.queue
    );
    assert_eq!(
        ordered(QueueOrder::LeavesUp),
        ["power::cell", "power::bus", "zeta", "root"]
    );
}

#[test]
fn from_the_roots_down_every_node_comes_before_what_lies_below_it() {
    assert_eq!(
        ordered(QueueOrder::RootsDown),
        ["root", "zeta", "power::bus", "power::cell"]
    );
}

#[test]
fn by_file_the_files_come_in_the_order_of_their_paths_and_each_in_its_own_order() {
    assert_eq!(
        ordered(QueueOrder::ByFile),
        ["power::cell", "power::bus", "root", "zeta"]
    );
}

#[test]
fn by_id() {
    assert_eq!(
        ordered(QueueOrder::ById),
        ["power::bus", "power::cell", "root", "zeta"]
    );
}

#[test]
fn a_namespace_tag_and_state_narrow_together() {
    let power = QueueChoice::new(
        Vec::new(),
        &[],
        &["power".to_owned()],
        QueueOrder::default(),
    );
    assert_eq!(listed(&power), ["power::cell", "power::bus"]);

    let root = QueueChoice::new(Vec::new(), &[], &["::".to_owned()], QueueOrder::default());
    assert_eq!(listed(&root), ["zeta", "root"]);

    let mass = QueueChoice::new(
        Vec::new(),
        &["#mass".to_owned()],
        &[],
        QueueOrder::default(),
    );
    assert_eq!(listed(&mass), ["zeta"]);

    let stale = QueueChoice::new(
        vec![StateFilter::ChangedSinceAccepted],
        &[],
        &[],
        QueueOrder::default(),
    );
    assert_eq!(listed(&stale), Vec::<String>::new());

    let both = QueueChoice::new(
        vec![StateFilter::NotAccepted],
        &["mass".to_owned()],
        &["power".to_owned()],
        QueueOrder::default(),
    );
    assert_eq!(listed(&both), Vec::<String>::new());
}

#[test]
fn every_node_walked_is_narrowed_by_tag_and_namespace_and_ordered() {
    let (argument, page) = loaded(&project());
    let choice = QueueChoice::new(Vec::new(), &[], &["power".to_owned()], QueueOrder::ById);

    assert_eq!(
        choice.arrange_ids(&argument.view, &page.targets),
        ["power::bus", "power::cell"]
    );
}

#[test]
fn the_blocked_state_keeps_the_blocked_nodes_it_admits_and_nothing_else() {
    // Arrange: `zeta` and `power::cell` as blocked, beside the queued targets.
    let (argument, page) = loaded(&project());
    let mut queue = page.queue.clone();
    queue
        .items
        .retain(|item| item.id != "zeta" && item.id != "power::cell");
    for (id, mode) in [("zeta", Mode::Fiat), ("power::cell", Mode::Fiat)] {
        queue.blocked.push(BlockedItem {
            id: id.to_owned(),
            mode,
            reasons: Vec::new(),
            held_by: Vec::new(),
        });
    }
    let blocked = |namespaces: &[String], tags: &[String]| {
        let arranged = QueueChoice::new(
            vec![StateFilter::Blocked],
            tags,
            namespaces,
            QueueOrder::ById,
        )
        .arrange(&argument.view, &queue);
        let blocked: Vec<String> = arranged.blocked.into_iter().map(|item| item.id).collect();
        (arranged.items.len(), blocked)
    };

    // Act / Assert: the blocked state keeps both, and no queued target.
    assert_eq!(
        blocked(&[], &[]),
        (0, vec!["power::cell".to_owned(), "zeta".to_owned()])
    );
    // A namespace or a tag narrows the blocked nodes too.
    assert_eq!(
        blocked(&["power".to_owned()], &[]),
        (0, vec!["power::cell".to_owned()])
    );
    assert_eq!(
        blocked(&[], &["mass".to_owned()]),
        (0, vec!["zeta".to_owned()])
    );
    // Another state keeps no blocked node.
    let not_accepted = QueueChoice::new(
        vec![StateFilter::NotAccepted],
        &[],
        &[],
        QueueOrder::default(),
    )
    .arrange(&argument.view, &queue);
    assert_eq!(not_accepted.blocked, Vec::new());
    assert_eq!(not_accepted.items.len(), 2);
}
