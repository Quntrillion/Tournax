use lettre::{
    message::header::ContentType,
    transport::smtp::authentication::Credentials,
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
};

pub async fn send_otp_email(
    gmail_user: &str,
    gmail_pass: &str,
    to: &str,
    otp: &str,
    purpose: &str,
) -> anyhow::Result<()> {
    let subject = if purpose == "register" {
        "TournaX - Verify Your Email"
    } else {
        "TournaX - Reset Your Password"
    };
    let action = if purpose == "register" {
        "complete your registration"
    } else {
        "reset your password"
    };

    let html = format!(
        r#"<div style="font-family: Arial, sans-serif; max-width: 480px; margin: 0 auto; background: #0f0f13; color: #ffffff; border-radius: 12px; overflow: hidden;">
      <div style="background: linear-gradient(135deg, #7c3aed, #4f46e5); padding: 32px; text-align: center;">
        <h1 style="margin: 0; font-size: 28px; font-weight: 800; letter-spacing: -1px;">TournaX</h1>
        <p style="margin: 6px 0 0; opacity: 0.85; font-size: 13px;">Compete. Win. Dominate.</p>
      </div>
      <div style="padding: 32px;">
        <h2 style="margin: 0 0 8px; font-size: 20px;">Your Verification Code</h2>
        <p style="color: #a0a0b0; font-size: 14px; margin: 0 0 24px;">Use the code below to {}. It expires in <strong style="color:#fff">10 minutes</strong>.</p>
        <div style="background: #1e1e2e; border: 2px solid #7c3aed; border-radius: 10px; padding: 24px; text-align: center; margin-bottom: 24px;">
          <span style="font-size: 40px; font-weight: 900; letter-spacing: 12px; color: #a78bfa;">{}</span>
        </div>
        <p style="color: #a0a0b0; font-size: 12px; margin: 0;">If you didn't request this, you can safely ignore this email.</p>
      </div>
    </div>"#,
        action, otp
    );

    let from_addr = format!("TournaX <{}>", gmail_user);
    let email = Message::builder()
        .from(from_addr.parse()?)
        .to(to.parse()?)
        .subject(subject)
        .header(ContentType::TEXT_HTML)
        .body(html)?;

    let creds = Credentials::new(gmail_user.to_string(), gmail_pass.to_string());
    let mailer: AsyncSmtpTransport<Tokio1Executor> =
        AsyncSmtpTransport::<Tokio1Executor>::relay("smtp.gmail.com")?
            .credentials(creds)
            .build();

    mailer.send(email).await?;
    Ok(())
}
