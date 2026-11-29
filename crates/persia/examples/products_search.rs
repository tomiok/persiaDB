//! A product catalog (ROADMAP 10.3.2): a schema with text, keyword and numeric fields built in code, documents put
//! as values, then searches with a filter, a sort, facet counts, and two ways of paging (`offset` and a cursor),
//! each result checked against what the catalog holds (SPEC §6.2, §7.1, §7.4, §7.5).
//!
//! ```sh
//! cargo run -p persia --example products_search
//! ```

use std::ops::Bound;

use persia::{
    Collection, CollectionSchema, Db, Document, FacetRequest, FieldId, FieldKind, Filter,
    FilterValue, KeywordOptions, Order, SchemaBuilder, SearchRequest, SearchResponse, Sort,
    SortKey, TextOptions, Value,
};

/// The catalog: id, title, brand, price, in stock.
const PRODUCTS: [(&str, &str, &str, f64, bool); 6] = [
    ("p1", "red running shoes", "acme", 89.0, true),
    ("p2", "blue running shoes", "zeta", 59.0, true),
    ("p3", "red trail shoes", "acme", 129.0, false),
    ("p4", "red rain coat", "zeta", 149.0, true),
    ("p5", "white tennis shoes", "acme", 69.0, true),
    ("p6", "red leather shoes", "orion", 199.0, true),
];

/// The catalog's fields, by id.
struct Fields {
    brand: FieldId,
    price: FieldId,
    in_stock: FieldId,
}

fn main() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Db::open(dir.path().join("catalog.persia"))?;
    let (products, schema, fields) = catalog(&db)?;
    filtered(&products, &fields)?;
    sorted(&products, &schema, &fields)?;
    faceted(&products, &schema, &fields)?;
    paged(&products, &schema, &fields)?;
    db.close()?;
    Ok(())
}

/// Creates the collection and puts the catalog into it.
fn catalog(db: &Db) -> anyhow::Result<(Collection, CollectionSchema, Fields)> {
    // A schema built in code: ids follow the field names' byte order (SPEC §6.2.1).
    let schema = SchemaBuilder::new("products")
        .field("title", FieldKind::Text(TextOptions::default()))
        .field(
            "brand",
            FieldKind::Keyword(KeywordOptions::default().facet(true)),
        )
        .field("price", FieldKind::F64 { stored: true })
        .field("in_stock", FieldKind::Bool { stored: true })
        .build()?;
    let field = |name: &str| -> anyhow::Result<FieldId> {
        Ok(schema
            .field(name)
            .ok_or_else(|| anyhow::anyhow!("no field {name}"))?
            .id())
    };
    let title = field("title")?;
    let fields = Fields {
        brand: field("brand")?,
        price: field("price")?,
        in_stock: field("in_stock")?,
    };
    let products = db.create_collection(schema.clone())?;
    for (id, name, by, cost, stocked) in PRODUCTS {
        let doc = Document::new(id)
            .with(title, Value::String(name.into()))
            .with(fields.brand, Value::String(by.into()))
            .with(fields.price, Value::F64(cost))
            .with(fields.in_stock, Value::Bool(stocked));
        products.put(&doc)?;
    }
    products.commit()?;
    println!("put {} products", PRODUCTS.len());
    Ok((products, schema, fields))
}

fn ids(page: &SearchResponse) -> Vec<&str> {
    page.hits.iter().map(|h| h.document.id()).collect()
}

/// A filter: red shoes by acme, in stock. Hits carry their stored fields.
fn filtered(products: &Collection, fields: &Fields) -> anyhow::Result<()> {
    let acme_in_stock = Filter::And(vec![
        Filter::Term {
            field: fields.brand,
            value: FilterValue::Keyword("acme".into()),
        },
        Filter::Term {
            field: fields.in_stock,
            value: FilterValue::Bool(true),
        },
    ]);
    let page = products.search(&SearchRequest::new("red shoes").filter(acme_in_stock))?;
    println!("\"red shoes\" by acme, in stock: {:?}", ids(&page));
    anyhow::ensure!(
        ids(&page) == ["p1"],
        "p3 is out of stock, p5 is not red: {:?}",
        ids(&page)
    );
    let brand = page.hits.first().and_then(|h| h.document.get(fields.brand));
    anyhow::ensure!(
        brand == Some(&Value::String("acme".into())),
        "the hit carries its stored brand"
    );
    Ok(())
}

/// A sort: every pair of shoes under 100, cheapest first, the price cap a range filter.
fn sorted(products: &Collection, schema: &CollectionSchema, fields: &Fields) -> anyhow::Result<()> {
    let under_100 = Filter::Range {
        field: fields.price,
        lower: Bound::Unbounded,
        upper: Bound::Excluded(FilterValue::F64(100.0)),
    };
    let by_price = Sort::new([SortKey::field(fields.price, Order::Asc)], schema)?;
    let page = products.search(&SearchRequest::new("shoes").filter(under_100).sort(by_price))?;
    let prices: Vec<f64> = page
        .hits
        .iter()
        .filter_map(|h| match h.document.get(fields.price) {
            Some(Value::F64(p)) => Some(*p),
            _ => None,
        })
        .collect();
    println!("shoes under 100, cheapest first: {prices:?}");
    anyhow::ensure!(prices == [59.0, 69.0, 89.0], "{prices:?}");
    Ok(())
}

/// Facets: how many shoes each brand has, most frequent first (SPEC §7.5).
fn faceted(
    products: &Collection,
    schema: &CollectionSchema,
    fields: &Fields,
) -> anyhow::Result<()> {
    let facet = FacetRequest::new(fields.brand, 10, schema)?;
    let page = products.search(&SearchRequest::new("shoes").facets([facet]))?;
    let counts: Vec<(String, u64)> = page
        .facets
        .first()
        .ok_or_else(|| anyhow::anyhow!("one facet was requested"))?
        .values
        .iter()
        .map(|v| (String::from_utf8_lossy(&v.value).into_owned(), v.count))
        .collect();
    println!("shoes by brand: {counts:?}");
    let expected = [("acme", 3), ("orion", 1), ("zeta", 1)];
    anyhow::ensure!(
        counts.iter().map(|(b, n)| (b.as_str(), *n)).eq(expected),
        "{counts:?}"
    );
    anyhow::ensure!(
        page.hits.len() == 5,
        "five pairs of shoes, {}",
        page.hits.len()
    );
    Ok(())
}

/// Paging: two hits a page, by price. `offset` skips from the top; a cursor continues after a hit (SPEC §7.4).
fn paged(products: &Collection, schema: &CollectionSchema, fields: &Fields) -> anyhow::Result<()> {
    let by_price = Sort::new([SortKey::field(fields.price, Order::Asc)], schema)?;
    let request = SearchRequest::new("shoes").sort(by_price).limit(2);
    let first = products.search(&request)?;
    let next = first
        .next_cursor()
        .ok_or_else(|| anyhow::anyhow!("a full page has a cursor"))?;
    let second = products.search(&request.clone().after(next))?;
    let by_offset = products.search(&request.clone().offset(2))?;
    println!(
        "page 1 {:?}, page 2 by cursor {:?}, page 2 by offset {:?}",
        ids(&first),
        ids(&second),
        ids(&by_offset)
    );
    anyhow::ensure!(ids(&first) == ["p2", "p5"]);
    anyhow::ensure!(ids(&second) == ["p1", "p3"]);
    anyhow::ensure!(
        ids(&second) == ids(&by_offset),
        "the two ways of paging agree"
    );
    Ok(())
}
