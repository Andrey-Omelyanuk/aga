use std::error::Error;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::var("DATABASE").unwrap_or_else(|_| "tasks.db".into());
    let app = tasks::app(tasks::open(&path)?);
    let listener = tokio::net::TcpListener::bind("0.0.0.0:3000").await?;
    println!("слушаю :3000, база {path}");
    axum::serve(listener, app).await?;
    Ok(())
}
